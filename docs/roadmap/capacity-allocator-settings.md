---
status: done
summary: Allocator values in force per process on the Capacity page, with a restart marker (released 2026-12-20, commit 2fe6895, broker job 6f761481)
---

# Capacity: allocator values in force (released 2026-12-20)

Released 12-20 as commit `2fe6895` (broker job `6f761481-8c39-4591-a3b6-e296e502ca97`, task
`capacity-allocator-settings`). It was parked earlier that day: the Capacity answer showed what
each process's allocator holds, but not the settings the process runs with, so a changed
`config/storage/storage-settings.json` could not be told apart from what a process applied at
its start.

Now each process (the API and every loop) records the allocator values it applied when it
started (`webagent_system::memory`; glibc's own value is 0, also when the file was invalid or
glibc refused a value) and reports them with its memory figures. The answer's `memory.file`
holds what the file says now, and each process's `restart_pending` says whether that differs in
a way that would change what the process does. The Capacity page's Memory section shows an
"allocator settings" row per process and a "takes effect at next restart" row only when the
flag is true. Read-only, behind the existing administrator check, no new route. How it reads:
`docs/capacity.md`.

Checked on the development app after release: the API and both loops show "memory pools glibc
default · trim at 32 MiB" and the automatic release, and no marker (the file equals what they
run with), at phone width and on desktop. The marker itself is covered by unit tests
(`restart_pending` in `crates/modules/system/src/memory.rs`, the page rows in
`web/admin/pages/capacity/capacity.test.mjs`), not yet seen live.
