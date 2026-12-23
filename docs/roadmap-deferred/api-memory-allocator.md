---
status: not pursued
summary: API memory allocator (measured 2026-12-03) - allocator limits not pursued; dictionary bound postponed
---

# API memory: allocator (2026-12-03)

**Not pursued 2026-12-23** (roadmap triage with the user). The automatic release of kept free memory (M1b) shipped (`auto_release`, `docs/capacity.md`). The items under "Not adopted or not pursued" are rejected. The dictionary bound (M2) is postponed. What would bring it back: for M2: dictionary memory measured above about 50 MiB, or accounts growing far past the tester's 803.

The API was killed at its 2 GiB limit during a long-chat level on 12-02.

Released:

- `abbc0b23` (M0): the storage settings file can be saved from the app.
- `39489e80` (M1): per-process memory and allocator counters on the Capacity page, an
  administrator action that gives free allocator memory back to the system, the
  `process.allocator` setting (`arena_max`, `trim_threshold_bytes`; both 0, which changes
  nothing) and an administrator alert when a container's program memory stays at 80 % of its
  limit.

Measured on the tester at `39489e80`: after a long 200-user level the API held 1,304 MB of
program memory with only about 104 MB in use; the rest was free memory the allocator kept, and
the release action took it to 427 MB. Start-up showed the same (702 MB to 177 MB). Evidence:
`work/unified-plan/allocator-measurement/report.md` in the control project.

Shipped later: the automatic release of kept free memory (M1b), `auto_release` in `docs/capacity.md`.

Postponed:

- **A bound for the compression dictionaries (M2).** The loaded dictionaries are never removed:
  about 251 KiB each, at most 46 MiB for the tester's 185 (803 accounts), growing with accounts.
  Planned: a byte budget that drops the least recently used and reloads it at next use.
  - Benefit: the one memory structure found with no bound that grows with accounts gets one.
  - Risk: a dropped dictionary costs a reload and unseal at its next use, and one still in use
    must never be dropped.

Not adopted or not pursued:

- **Allocator pool limit (`arena_max`).** Left at 0.
  - Benefit: memory after the level fell from 1,304 MB to 934-1,190 MB (settings 8, 4 and 2).
  - Risk that stopped it: reads that users see got slower: cursor read p90 went from 1.68 s to
    2.33-4.74 s, and API processor time per run rose 14-27 %. One level per setting.
- **SQLite process-wide soft heap limit.**
  - Benefit: a hard target for the memory SQLite's page caches use.
  - Risk that stopped it: it adds allocation accounting to every SQLite allocation, unmeasured.
- **A smaller SQLite page cache per connection** (dropped 12-03).
  - Benefit: a lower worst case if many account connections are open and warm.
  - Risk that stopped it: measured live memory is only about 104 MB, and a smaller cache means
    more page reads on long chats.
- **One real-byte budget for all JSON caches.**
  - Benefit: honest memory numbers; at most about 100 MB at the time of the design.
  - Risk that stopped it: it touches counter-checked kept copies, which sit close to access
    checks, for little gain.
