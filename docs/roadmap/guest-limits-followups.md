---
status: roadmap
summary: Guest limits parked follow-ups (2026-12-14) - archive expired guest data, per-agent accounts, queue position, active-user counting, Cloudflare client proof, admin guest default, owner-only counts
---

# Guest limits: parked follow-ups (2026-12-14)

**Review 2026-12-20 (session "Roadmapper").** Package for the parts that need no decision (queue position, explicit default of 500) and a verdict per bullet: `work/roadmap-prs/guest-limits-buildable/` in the control project.

From the guest-limits design (`docs/guest-accounts.md`, `docs/person-limits.md`). None is built.

- **Archive expired guest data instead of deleting it.** The retention pass (`docs/guest-accounts.md`,
  "Retention") deletes an expired guest's chats and folder for good.
  - Options: heavy compression, a secondary server, remote storage, or the owner's own storage or
    an export they download.
  - Waits for: the user choosing where archives live and who may read them.
- **Account scope: per agent or per owner, with explicit linking.** Accounts are app-wide, so one
  sign-up links a person across unrelated websites that happen to use the app.
  - Direction: accounts belong to an agent or an owner; linking two is an explicit act by the person.
  - Waits for: a decision on how upgrade-in-place ("Sign-up upgrades the guest in place") behaves
    per scope.
- **Waiting-line position for the `agent_users_at_once` queue.** Show a visitor in the line "3rd in
  queue, your run will start soon", counting down as the line moves.
  - Waits for: the queue exposing each waiter's position cheaply to the chat and the widget.
- **Refine what counts as an active agent user.** Widget-trigger auto-runs can count visitors who
  never typed a message against `agent_users_at_once`.
  - Direction: count only a visitor who sent a message, not one whose page event started a run.
  - Waits for: the widget-trigger design (`work/widget-triggers/design.md`) settling which runs
    are visitor-started.
- **Cloudflare client-proof header.** Public visitors currently all arrive as address `0.0.0.0`
  because `x-webagent-client-proof` is not added at the edge, so the per-address guest caps
  (`guests_per_address_per_day`) are shared app-wide on the public origin.
  - Direction: add the header in a Cloudflare rule for `dev.webagent.live` (and production later),
    then prove one visitor's address reaches the admission step.
  - Waits for: the Cloudflare change; the app side already reads the header.
- **Explicit new-guest default for administrators' agents.** `shared_default` has no tier ceiling,
  so its new-guest cap is the agent's own setting, or else the built-in fallback
  `request_limits.default_guests_per_agent_per_day` (500). The design did not set a per-agent figure
  for administrators, so the 500 is implicit and not in the shipped policy file.
  - Direction: set an explicit default for administrators' agents in the shipped policy file, so the
    cap does not depend on the fallback. Lean 300 (the figure raised in review), but the number is
    unconfirmed in the design docs.
  - Waits for: the user choosing the number (300 or 500); the app-wide `app_guests_per_day` (500)
    stays as the separate cap across all administrators' agents.
- **Operator visibility of guest counts on Member access.** The counts (cap and its source, guests
  admitted in 24 hours, retention) are sent when `rights.can_manage` is true (`crates/modules/agents/host/api.rs`),
  and `can_manage` is true for every active operator (`crates/modules/access/src/repository.rs`). So
  operators see them, not only the owner, although `docs/person-limits.md` says "managers".
  - Direction: owner-only. The cap's plan ceiling and the owner's own number are the owner's account
    data, and an operator needs only the busy message. Operators keep the agent's own settings and
    Access policy; the counts move to the owner and administrators.
  - Waits for: the user confirming owner-only. Until then the code and doc stay as they are.
