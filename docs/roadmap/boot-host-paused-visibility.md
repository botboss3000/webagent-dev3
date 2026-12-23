---
status: planned
summary: Show the boot host's paused state (component_paused) on the Builds page's boot recovery card or health status, so a refused planner does not switch off recovery silently
---

# Boot host paused state is invisible (parked 2026-12-22)

**Scheduled 2026-12-23** (roadmap build agreed with the user). Grouped with the other small broker fixes into few broker installs; also send a notice when the boot host pauses, with the time it paused.

When the boot host cannot start its planner (`Engine.adopt` fails in
`build-service/boot_host.py` `Host.reconcile`), it sets `component_paused` in
`/var/lib/webagent/<instance>/boot-supervisor/adoption.json` and its automatic container
recovery stops until the planner starts again. The app itself still comes up (the app
containers use Docker's `unless-stopped` policy), but nothing reads `component_paused`:
no Builds page card, health endpoint or notice shows it. Since the planner became
non-dumpable (broker job cf5e3f90, commit dfa1850) an older launcher makes it refuse to
start, so this state can now occur after a launcher revert in the wrong order
(docs/security-spec.md DATA-10).

Wanted: show `component_paused` (and the time it started) on the Builds page's boot recovery
card or the health status, and raise a notice when it stays true past a few reconcile ticks.
