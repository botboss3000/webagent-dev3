---
status: deferred
summary: A very long saved chat is read and rewritten whole on open; measured 2026-12-23, not slow enough to build
---

# Chat page: a very long saved chat is read whole (deferred 2026-12-23)

**Deferred 2026-12-23 after measurement** (roadmap build agreed with the user: build only if opening a long saved
chat is slow). Package: `work/roadmap-prs/chat-long-saved-copy/` in the control project.

The browser's saved copy (`web/chat/core/conversation-cache.js`, IndexedDB; at most 30 conversations per user, each
for 7 days) bounds how many chats it keeps but not how long one may be. On open, `open()` in
`web/chat/core/client.js` reads the whole saved copy (`readConversation`, `getAll`), merges the server's changes into
it (`mergeDelta`), holds all of its messages in page memory (the transcript window's `all`), and `saveConversation`
then deletes and rewrites every saved row, on every open. A copy only grows long when the reader scrolls far up
(each older page is added) or many messages arrive while the chat is closed; a cold open reads only the tail.

## Measurement (2026-12-23)

Method: headless Chrome with the development login, one test chat whose saved copy was seeded with N synthetic rows
of the real row shape (1-4 KB of text each, about 2.5 KB on average), then reopened. Desktop 1280 px at normal CPU,
and phone 390 px with the processor slowed 4x. Medians of 3 runs.

| Saved rows | First row drawn (desktop / phone 4x) | Page memory after GC (desktop / phone) | Saved-copy read | Whole-copy rewrite per open |
|---|---|---|---|---|
| 0 | 2.45 s / 2.60 s | 7.3 / 4.5 MB | under 10 ms | under 10 ms |
| 2,000 | 1.82 s / 3.90 s | 12.6 / 9.8 MB | 0.2 s | 1.2 s (outliers 6 s, 10 s at 4x) |
| 5,000 | 1.88 s / 2.88 s | 20.5 / 17.7 MB | 0.3-0.5 s | 1.4-2.0 s |
| 10,000 | 1.73 s / 4.66 s | 33.7 / 30.7 MB | 0.6-1.1 s | 3.1-3.9 s (outlier 19 s at 4x) |

- The first drawn row does not clearly move up to 5,000 rows: runs with no saved rows alone ranged 1.1-3.0 s
  (desktop) and 2.1-4.6 s (4x), mostly server and network. Only 10,000 rows at 4x looks slower (about +2 s).
- Page memory grows by about 2.6 MB per 1,000 saved rows; the drawn rows stay bounded (30).
- The largest cost is the rewrite of the whole copy that runs after the draw on every open.
- The rule agreed for building (at 2,000 rows: more than 300 ms slower on desktop or 1 s at 4x, or 20 MB more
  memory) was not met.
- Limits: headless Chrome, synthetic text, 3 runs; the rewrite was timed by replaying the same delete and put in
  the page, not inside `saveConversation`.

## If it comes back

- **First to build:** write only the rows that changed (`saveConversation` deletes and puts only rows from the
  lowest seq the open read), which removes the per-open rewrite. Then, only if still needed, read only the newest
  part of the copy on open and serve older pages from the copy (package steps 1 and 3).
- **What would bring it back:** a real user's saved copy of 5,000 or more rows, or slow chat opens reported.
