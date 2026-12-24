---
status: planned
summary: Partly shipped - the unused stable / stable_sha256 launcher.json fields go at the next launcher update; the stable file copy on the host remains
---

# Unused stable launcher fields (parked 2026-12-22)

**Partly shipped** (broker task `broker-ability-files`): the code no longer writes `stable` and
`stable_sha256`, so the fields go at the next Host Admin `boot_launcher_update` or `supervisor_update`,
which the user decides. **Remaining, not started:** the `stable` file copy on the host is not deleted;
its removal is a later task of its own.

`/var/lib/webagent/<instance>/boot-supervisor/launcher.json` carries `stable` and
`stable_sha256` beside `sha256`, and a `stable` copy of an earlier launcher sits in the same
folder. No code reads either: `Engine.adopt` in `build-service/boot_host.py` checks only
`launcher` against `sha256`, and Host Admin `boot_launcher_update` keeps its own undo
snapshots. They suggest a fallback that does not exist.

Wanted: drop the fields and the copy through a Host Admin action (or the next
`supervisor_update`), after confirming again that nothing reads them.
