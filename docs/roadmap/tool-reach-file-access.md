---
status: roadmap
summary: Tool reach and file access (parked 2026-11-06) - egress proxy with allowlist, one config of allowed folders and hosts, computer access as its own ability, hidden /proc, sandbox connect-rule cost
---

# Tool reach and file access (2026-11-06)

**Review 2026-12-20 (session "Roadmapper").** Review findings (`work/roadmap-prs/sandbox-connect-rules-cost/` in the control project, `drop-live-checkout-prefix/`, `proc-hidepid/STATUS.md`, `tool-reach-other/STATUS.md`): commands already run through the Rust runner, and the connect-rule cost that remains is in its ruleset (the 75 ms figure has no measurement behind it; measure first). `/live-checkout` is still the file tools' virtual root; only two retired instruction texts can go. The `hidepid` mount is not recommended: commands already cannot read `/proc`, and the mount would need a capability the worker container does not have. Egress proxy, the installation config file and computer access are one design with decisions to settle first.

File tools and command sandboxes reach only the session workspace and checkout
source; commands connect over TCP only to 80/443, their preview ports and the
ephemeral range. Deferred:

- Egress proxy: an in-app HTTP(S) proxy allowing hosts from an installation list,
  the only place commands may connect; also covers UDP and raw sockets. Build it
  with computer access.
- Installation config file: one JSON file of allowed folders and hosts,
  defaulting to app self-editing scope; computer access never widens that.
- Computer access as its own ability: off by default, approvals on, never
  reaches the app's `state/`.
- `/proc` visibility: fix with a `hidepid` mount, not a sandbox block.
- Drop the old `/live-checkout` seed prefix once nothing stored uses it.
- Python sandbox connect rules cost about 75 ms per command; move to the Rust
  runner or batch the rules.
