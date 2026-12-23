---
status: roadmap
summary: Real push notifications (Web Push) for run events such as a usage-limit auto-resume (parked 2026-12-22, issue #256) - no push code exists; choices on channel, events and consent open
---

# Push notifications for run events (parked 2026-12-22)

Issue #256 (Notifications, improvement). Parked by session "Issue fix 9: unsure and forks".

**What is wanted.** A phone or desktop notification when something happens in a run while the
user is not looking at the chat: above all when a run stopped by a usage limit resumes by
itself, and also when a run finishes, fails, or waits for an approval or a form answer.

**What exists today.** No push code. Run events reach the user only inside the app: the chat
page's own stream and the in-app Notifications page. Administrator alerts
(`crates/modules/notifications/src/alerts.rs`) list the channels `in_app`, `ntfy`, `email` and
`twilio`, but only `in_app` is implemented. The web app registers no service worker and holds
no push subscription or VAPID key.

**Open choices.**
- Channel: Web Push from the browser (needs a service worker, a VAPID key pair kept as a
  credential, and a subscription per device), or the existing `ntfy` channel name (an outside
  service; simpler, but run text leaves the server).
- Which events, and whether each user picks them per agent or per chat.
- What a notification may say: a run's text can be private, so the default is likely the chat
  title and the event only.
- Consent and removal: per device, revocable from Settings; a subscription that fails is
  dropped.
- Guests and members: whether they may subscribe at all.

**Where it would go.** A `notifications` module part for subscriptions and sending; the run
event hooks the engine already uses for background notices; a Settings page section.
