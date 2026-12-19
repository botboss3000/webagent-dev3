---
status: done
summary: Chat snapshot sends only the runs that changed (released 2026-12-02)
---

# Chat snapshot: send only the runs that changed (released 2026-12-02)

Released 12-02 as commit `474efeab`, after being parked earlier that day. Every
`GET /sessions/{id}` answer carries a `run_cursor`; a cursor read that sends it back as
`runs_after` gets only the runs written since, plus the ids of the 100 newest runs, and the page
merges them. Measured on development on a 100-run chat: 62 % less API processor time per idle
read (about 52 to 19.5 ms), and the run data per idle read fell from 140.9 KB to 4.0 KB.

Still open:

- **One-time backfill of old runs.** Runs saved before the run-view releases (up to `aafbec7`,
  which added who may decide an approval to the run view) still take the full path: the whole
  run record is read for them until they are saved again.
  - Benefit: old long chats would get the same cheaper reads as new ones (not measured).
  - Risk that stopped it: a backfill rewrites stored run views of existing chats once, for a gain
    only on old chats that are still read; the measured gains came without it.
