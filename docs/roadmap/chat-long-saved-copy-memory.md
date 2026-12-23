---
status: planned
summary: A very long saved chat loads its whole saved copy into page memory (parked 2026-12-20)
---

# Chat page: a very long saved chat is read whole (parked 2026-12-20)

**Scheduled 2026-12-23** (roadmap build agreed with the user). Measure first; build only if opening a long saved chat is slow.

**Review 2026-12-20 (session "Roadmapper").** Package (measure first): `work/roadmap-prs/chat-long-saved-copy/` in the control project. The review adds that the saved copy is also rewritten whole on every open.

The browser's saved copy (`web/chat/core/conversation-cache.js`, IndexedDB; at most 30
conversations per user, each for 7 days) bounds how many chats it keeps but not how long one
may be. On open, `open()` in `web/chat/core/client.js` reads the whole saved copy, merges the
server's changes into it (`mergeDelta`) and holds all of its messages in page memory, before the
transcript window draws only the part near the reader's place. The first-open tail read
(shipped 2026-12-03, `47bbe14c`; `docs/chat-scrolling.md`) limits what a chat without a saved copy loads, but a chat whose
saved copy already grew to thousands of rows is read whole each time.

- **Read only the newest part of a long saved copy on open, and read older rows from the saved
  copy as the reader scrolls up.**
  - Benefit: opening a very long chat holds and merges only what is shown, so page memory and
    open time stop growing with the chat's length.
  - Risk that stopped it: the delta merge needs the copy's tail and its first sequence, and the
    "older" loader must extend a partial copy without gaps; it needs measurement on a chat of
    several thousand rows first (the 522-message chat was the largest checked).
