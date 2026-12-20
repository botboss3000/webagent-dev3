---
status: roadmap
summary: Chat page checks not done after the live-rows release (parked 2026-12-20) - saved-copy fix tested only by unit test; real phone, dark theme and embed widget unchecked
---

# Chat page: unchecked after the live-rows release (parked 2026-12-20)

The live-rows release (commit `731bf09c`, broker job `3b90a071`, 2026-12-03) was checked on
desktop and a phone-width window in the light theme, on real agent runs. Left unchecked
(`work/unified-plan/chat-scroll-check/build-report.md` in the control project):

- **The saved-copy fix** (a newest non-notice row that is `live:` or kept is not saved, and
  `last_seq` ends just before it, in `web/chat/core/conversation-cache.js`) is covered at the
  merge level by a unit test only, not in a browser reopen.
- **A real phone**, the **dark theme** and the **embedded chat widget** were not looked at.

- **Check these three in a browser and fix what shows.**
  - Benefit: the transcript changes of that release are known to hold where users read chats,
    not only in a desktop window at phone width.
  - Risk that stopped it: none in the change itself; it is manual work that needs a real phone
    and the widget on a host page, so it was not scheduled.
