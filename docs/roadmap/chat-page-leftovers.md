---
status: planned
summary: Chat page checks after the live-rows release, scheduled 2026-12-23 - saved-copy reopen in a browser, dark theme, embedded widget
---

# Chat page: checks left after the live-rows release (scheduled 2026-12-23)

The live-rows release (commit `731bf09c`, broker job `3b90a071`, 2026-12-03) was checked on desktop and a phone-width
window in the light theme, on real agent runs. Scheduled: check these in a browser and fix what shows.

- **The saved-copy fix** (a newest non-notice row that is `live:` or kept is not saved, and `last_seq` ends just before
  it, in `web/chat/core/conversation-cache.js`) is covered at the merge level by a unit test only: check it in a
  browser reopen.
- **The dark theme** of the chat page.
- **The embedded chat widget** on a host page.

A check on a real phone is postponed: `docs/roadmap-deferred/chat-page-leftovers.md`.
