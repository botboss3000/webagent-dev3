---
status: planned
summary: Resumed-run notice card stays in the chat page until it is reopened (parked 2026-12-20) - the server deletes the card without naming it; fix needs the server to name removed rows
---

# Chat page: resumed-run notice card stays until reopen (parked 2026-12-20)

**Scheduled 2026-12-23** (roadmap build agreed with the user). Built with the chat page leftovers.

**Review 2026-12-20 (session "Roadmapper").** Package: `work/roadmap-prs/chat-resumed-run-notice/` in the control project. The review found a second deleter of notice rows, the loop-stall sweep in `src/api/loop_stall.rs`.

When a failed or error-stopped run resumes, the server deletes that run's notice row
(`notice:<run id>`, kept by `sync_run_notice` in `crates/modules/engine/src/repository.rs`,
which says a run that leaves that state "loses its notice"). The chat page never learns of the
deletion: it reads only the rows after its last one (`recover` in `web/chat/core/client.js`,
`?since=&tail=1`), and nothing in that answer names a removed row. The card therefore stays on
screen until the chat is opened again. Undo and fork are not affected: they raise
`history_revision`, which reopens the chat. The gap is pinned by the test "known gap: a notice
deleted on resume stays in the page until it reopens" in
`web/chat/transcript/replaced.test.mjs`. Evidence: `work/unified-plan/chat-scroll-check/build-report.md`
in the control project ("Not fixed / not checked").

- **The server names removed rows in the read the page already makes.**
  - Benefit: a resumed run's old failure card disappears at once, without a reopen, and the
    "known gap" test can become an ordinary test.
  - Risk that stopped it: the read answer is shared by every chat page, so a new field needs a
    check that it adds nothing to an access decision and that an old page ignores it safely; it
    was held back until the user approved it (handoff 39, item 2).
- **Alternative: the page removes any held notice inside the newest-50 range that the snapshot
  no longer contains** (a small remove call on the transcript window). No server change, but it
  guesses from absence, so it needs the same range rule the server uses for those rows.
