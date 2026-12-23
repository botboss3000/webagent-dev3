---
status: planned
summary: Computer access, egress proxy and allowed-folders file - design only (scheduled 2026-12-23); the user decides on building after reading it
---

# Computer access, egress proxy and allowed folders (design)

Scheduled 2026-12-23 as a **design only**. Nothing is built, and nothing is built from this file until the user has
read the design and decided. Split out of `docs/roadmap/tool-reach-file-access.md`, where the review of 2026-12-20
found these three are one design with decisions to settle first.

**Today.** File tools and command sandboxes reach only the session workspace and checkout source; commands connect
over TCP only to ports 80/443, their preview ports and the ephemeral range.

**To design.**
- **Egress proxy:** an in-app HTTP(S) proxy allowing hosts from an installation list, the only place commands may
  connect; it also covers UDP and raw sockets.
- **Allowed-folders file:** one JSON file of allowed folders and hosts, defaulting to the app's self-editing scope.
- **Computer access as its own ability:** off by default, approvals on, never reaching the app's `state/`, and never
  wider than the allowed-folders file.
