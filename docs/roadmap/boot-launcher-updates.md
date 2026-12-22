---
status: wip
summary: The root-installed boot launcher is never updated by a release (parked 2026-12-20)
---

# Boot host: the launcher is never updated by a release (parked 2026-12-20)

In progress (broker task `boot-launcher-update`): releases now carry and record the launcher, and Host Admin
`boot_launcher_update` installs it (docs/host-administrator.md). This file is removed once the boot planner is
back on `serve`.

The boot host (`build-service/boot_host.py`, unit `webagent-boot-development`) starts the boot
planner (`crates/boot-service`) through a fixed launcher,
`/var/lib/webagent/development/boot-supervisor/launcher`, checked against its receipt
`launcher.json` (root-owned, installed by hand on 2026-10-18 from release `097d0a9c`). The
launcher applies the Engine launch sandbox (`crates/modules/engine/src/sandbox.rs`, through
`src/boot_host_main.rs`) before it runs the planner.

Releases rebuild the launcher (`Dockerfile:50`, `/out/webagent-boot-host` in the builder stage)
but do not copy it into the runtime image, and neither the broker nor any release step installs
it. So a change to the launch sandbox reaches the loop's and the API's services at once but never
the boot planner. Broker task `memory-wipe` (2026-12-20) hit this: its first release let services
call `prctl(PR_SET_DUMPABLE, 0)`, the old launcher refused it, the boot planner refused to start,
and the release ended uncertain and was rolled back. The boot planner now keeps the dumpable flag
(`serve_keeping_dump_flag`; it holds no secrets) until the launcher is updated.

- Benefit: launch-sandbox changes reach the boot planner too; the boot planner can then become
  non-dumpable like the other engine services (switch `crates/boot-service` back to `serve`).
- Risk that stopped it: the launcher is a root host authority executable. Updating it needs an
  attested way to publish the built binary (it is not in the runtime image today), a root install
  with a new receipt, and a boot host restart: a broker and host change with its own approval.
- What the install would be, once the binary is published (for the operator, as root):
  install the binary as `launcher.new` (owner root, mode 0555) beside the old one, keep a copy of
  `launcher` and `launcher.json`, write the new `sha256` and `release_id` into `launcher.json`,
  move `launcher.new` over `launcher`, then `systemctl restart webagent-boot-development`.
  Undo: put the kept copies back and restart the unit.
