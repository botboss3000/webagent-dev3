---
status: planned
summary: Guest limits follow-ups scheduled 2026-12-23 - real visitor addresses, guest archive, one account per owner
---

# Guest limits: scheduled follow-ups (2026-12-23)

From the guest-limits design (`docs/guest-accounts.md`, `docs/person-limits.md`). None is built; the user decided the
choices below on 2026-12-23. Postponed items: `docs/roadmap-deferred/guest-limits-followups.md`.

- **Real visitor addresses.** Public visitors all arrive as address `0.0.0.0` because `x-webagent-client-proof` is not
  added at the edge, so the per-address guest caps (`guests_per_address_per_day`) are shared app-wide on the public
  origin. The app already reads the header. The Cloudflare rule for `dev.webagent.live` is the user's step; the work
  gives exact instructions for it and then proves one visitor's address reaches the admission step.
- **Guest archive instead of deletion.** The retention pass (`docs/guest-accounts.md`, "Retention") deletes an expired
  guest's chats and folder for good. Decided: archive them compressed and encrypted on this server, counted in the
  agent owner's storage. The owner can open, download and delete an archive; an archive is deleted for good after
  1 year (a setting).
- **One account per owner.** Accounts are app-wide today, so one sign-up links a person across unrelated websites that
  use the app. Decided: one account covers one owner's agents, with separate accounts per owner; people link their
  accounts themselves; a guest who signs up keeps their chats with that owner.
