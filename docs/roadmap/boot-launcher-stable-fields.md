---
status: parked
summary: Remove the unused stable / stable_sha256 fields from the boot host's launcher.json
---

# Unused stable launcher fields (parked 2026-12-22)

`/var/lib/webagent/<instance>/boot-supervisor/launcher.json` carries `stable` and
`stable_sha256` beside `sha256`, and a `stable` copy of an earlier launcher sits in the same
folder. No code reads either: `Engine.adopt` in `build-service/boot_host.py` checks only
`launcher` against `sha256`, and Host Admin `boot_launcher_update` keeps its own undo
snapshots. They suggest a fallback that does not exist.

Wanted: drop the fields and the copy through a Host Admin action (or the next
`supervisor_update`), after confirming again that nothing reads them.
