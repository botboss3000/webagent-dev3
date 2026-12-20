---
status: wip
summary: Allocator values in force per process on the Capacity page, with a restart marker (in progress, broker task capacity-allocator-settings, 2026-12-20)
---

# Capacity: allocator values in force (in progress, broker task capacity-allocator-settings, 2026-12-20)

In progress: the memory report of each process now carries the allocator setting it applied
at its start, `memory.file` holds the file's current values and each process has a
`restart_pending` flag (`docs/capacity.md`). The text below is the original parked entry.

`storage_in_force` in the administrator's capacity answer (`src/api/system/capacity.rs`, filled
from `webagent_storage::pool::in_force()` and the loops' own records) shows the storage values each
process runs with. The allocator values a process applied at its start (`process.allocator`:
`arena_max`, `trim_threshold_bytes`, and the `auto_release` switch and numbers) are not in it:
the `memory` part of the answer shows only what the allocator holds (in use, free) and the
automatic release counters. Since the shipped file sets `trim_threshold_bytes` to 32 MiB, whether
a running process really has it applied (they are read at start, so a process can differ from the
file until the next release) can only be told from the file, not from the answer.

- **Report the applied allocator setting beside each process's other in-force values.**
  - Benefit: the page and an operator can see which values each process runs with, and a
    difference from the file after a settings change is visible, as it already is for the pool
    values.
  - Risk that stopped it: low; it is a read-only field on the capacity answer, but it needs the
    storage module to record the applied values at start (the allocator code applies them from `main` and keeps no copy for the answer) and a Capacity page row.
