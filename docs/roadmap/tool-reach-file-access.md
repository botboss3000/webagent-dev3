---
status: planned
summary: Tool reach, scheduled 2026-12-23 - drop the old /live-checkout seed prefix; measure the sandbox connect-rule cost and build only at about 15 ms or more
---

# Tool reach and file access (scheduled 2026-12-23)

File tools and command sandboxes reach only the session workspace and checkout source; commands connect over TCP only
to 80/443, their preview ports and the ephemeral range. Commands already run through the Rust runner. Not built:

- **Drop the old `/live-checkout` seed prefix.** `/live-checkout` is still the file tools' virtual root; only the two
  retired instruction texts that name the old seed prefix go.
- **Sandbox connect-rule cost.** The cost left is in the Rust runner's ruleset; the old 75 ms figure has no
  measurement behind it. Measure first; build a cheaper ruleset only if it costs about 15 ms or more per command.

The egress proxy, the allowed-folders file and computer access are one design: `docs/roadmap/computer-access.md`.
`/proc` visibility is not pursued: `docs/roadmap-deferred/tool-reach-file-access.md`.
