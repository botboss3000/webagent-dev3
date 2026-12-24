---
status: planned
summary: Browser push notifications for run events (scheduled 2026-12-23, issue #256) - Web Push per device, with a preview line, each event switchable
---

# Push notifications for run events

Issue #256 (Notifications, improvement). Planned, not built. Decided with the user on 2026-12-23.

**What exists today.** Release 1 of 4 (broker task `push-release-1`) adds the server part with the setting off:
device records, the server key (VAPID), message encryption, address rules and the routes, with only the first and test
notifications (`docs/push-notifications.md`). Run events still reach the user only inside the app: the chat page's own
stream and the in-app Notifications page. Administrator alerts (`crates/modules/notifications/src/alerts.rs`) list the
channels `in_app`, `ntfy`, `email` and `twilio`, but only `in_app` is implemented. The web app registers no service
worker yet (release 2).

**Planned.**
- Channel: browser Web Push, one subscription per device (a service worker, a VAPID key pair kept as a credential).
  The user can remove a device from Settings; a subscription that fails is dropped.
- Content: the chat title, the event, and the first line of the reply or question (a preview).
- Events, each switchable by the user: needs an approval or an answer; failed or stopped; resumed by itself (for
  example after a usage limit); finished, only for runs over about 1 minute.
- Where it goes: a `notifications` module part for subscriptions and sending; the run event hooks the engine already
  uses for background notices; a Settings page section.
