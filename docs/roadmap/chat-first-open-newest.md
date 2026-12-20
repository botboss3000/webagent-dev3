---
status: done
summary: Chat page first open loads only the newest part (parked 2026-12-02)
---

# Chat page: first open loads only the newest part (parked 2026-12-02)

**Review 2026-12-20 (session "Roadmapper").** Shipped on 2026-12-03 (commit `47bbe14c`, "Chat opens only its tail; older pages load on scroll"). The text below is the parked state from before that release. What is still open is in `chat-long-saved-copy-memory.md`.

What it is: a chat opened without the browser's saved copy asks the server for only the newest
messages (for example 60) with a cursor, and older parts load when the reader scrolls up; the
saved copy grows as pages arrive. Evidence: `work/unified-plan/long-chat-page-speed/report.md`
in the control project (item 4).

Measured 12-02 on development, 250-item chat, after the open reads only the session row first
(commit `41d70cd`): a cold open (no saved copy) reads the whole history once, 515.8 KB
uncompressed, 64.9-66.9 KB on the wire, 0.6-1.8 s; the newest message showed after 3.5-5.7 s on
desktop. A warm open (saved copy: at most 30 chats per browser, 7 days) already reads only new
messages plus the newest 50, 22.9 KB on the wire, and showed the newest message after 3.2-3.9 s.
A profile of the cursor read put message rows at 0.2 % of its API processor time; before commit
`aafbec7` the runs it carries cost about 63 %, after it about 30 % (20.4 + 9.7).

- Benefit: a cold open of a 250-item chat would read about 60 messages instead of 250 (estimate:
  about 50 KB less on the wire per cold open). Warm opens gain nothing.
- Risk that stopped it: the bytes saved are small next to the runs cost, and these parts of the
  page assume the whole chat is in memory (`web/` at `4d5bd8d`):
  - the saved reading position (`web/chat/core/transcript-window.js` `open()` finds the saved seq);
  - scroll-up loading, which draws older rows from memory and would have to ask the server;
  - the panel-answer filter (`web/chat/messages/messages.js` `setPanelAnswers`);
  - undo and fork from a message (message id and seq);
  - the saved copy in IndexedDB (`web/chat/core/conversation-cache.js`), the base of every
    cursor read on the next open;
  - Refresh message (`web/chat/session/session.js` reads a full snapshot to find one message).
  The task list, the More menu's run facts, copy and full view do not need older messages; there
  is no in-chat search, jump-to-message or whole-chat export in `web/` today.
- Files it would touch: `crates/modules/chat/host/api/sessions.rs`, `src/storage/mod.rs`
  (`chat_snapshot_*`), `web/chat/core/client.js`, `web/chat/core/conversation-cache.js`,
  `web/chat/core/transcript-window.js`.
- Released before parking it: the open reads the session row (`41d70cd`), the run-progress poll
  uses the cursor read (`4d5bd8d`), the run rows read the run view (`aafbec7`). Revisit if cold
  opens of long chats are still slow for users, or when the tester long-chat level
  (`loop-cpu-profile.md` section 21 in the control project) shows the full read as the limit.
