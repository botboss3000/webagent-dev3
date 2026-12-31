---
status: contract
summary: Outbound notifications contract, including per-session callbacks
covers: crates/modules/notifications/src/outbox.rs, crates/modules/notifications/src/staging.rs, crates/modules/notifications/src/readers.rs, crates/modules/notifications/src/cursor.rs, crates/modules/notifications/src/connections.rs, crates/modules/notifications/src/callbacks.rs, crates/modules/notifications/src/callback_storage.rs, crates/modules/notifications/host/api.rs, crates/modules/notifications/host/callbacks.rs, config/notifications/callbacks.json, config/notifications/callbacks.settings.json, crates/web-egress/src/lib.rs
---

# Dev 3 outbound notifications — Phase 1

Owner-reviewed Phase 0 contract, revised 2026-10-09. Development only.
Widget engagement is excluded. Phase 2 supplies webhook subscriptions,
dispatcher, signing, delivery receipts and Identity UI. Native channels and
the assistant-side monitor are later work.

## Event contract

The canonical application-owned notification_outbox has an increasing global
seq, stable event_id, type, session_id, optional run_id, agent_id, actor,
payload JSON, and created_at (server epoch seconds). Internal source_user and
source_seq identify the transactionally staged source. schema_version is 1.
Payloads are plaintext metadata: schema version and a fixed lifecycle status.
No message text, tool names/arguments/results, approval contents, URLs,
credentials, model outputs, raw errors or user-entered strings are exported.
IDs and metadata are administrator-only operational data; file permissions and
HTTP authorization protect them. No payload encryption is required.
Credential records remain sealed and token values are never stored or logged.

Supported events:
- session.created: committed API session creation, once per session.
- message.received: committed user chat insertion, including manager submissions,
  once per incoming message. Receipt retries and manager acceptance do not repeat it.
- run.started: first successful execution claim, once per run; resumes do not repeat it.
- run.completed: committed final publication, once per run.
- run.failed: committed terminal failure, once per run.
- run.waiting_approval: committed wait, once per distinct approval checkpoint.
- session.help_requested, session.help_taken, session.help_cancelled and session.help_resolved: somebody asks for a
  person in a chat, staff take the request, it is withdrawn before anybody took it, it ends or its time runs out
  ([shared-conversations/staff-in-a-chat.md](shared-conversations/staff-in-a-chat.md)). A subscription of the Outbound Notifications package gets
  only the events it names, so none of them is forwarded until somebody adds it there.

Source transactions add notification_stage metadata and a notification_emitted
deduplication marker. A failed transaction emits nothing. The API-owned relay
uses Store methods to read bounded staging batches for known users. Canonical
inserts and the source watermark commit in one application transaction before
source acknowledgement. The watermark survives retention, preventing a crash
retry from resurrecting pruned events. Source deduplication markers are retained
with the source resource lifetime. Staging is capped at 10,000 rows per user;
capacity exhaustion fails the originating transaction rather than silently
dropping its event. Global ordering is relay order, not cross-user execution
order; created_at preserves the source timestamp. There is no historical
reconstruction from existing conversations.

Push notification rows (`push.*` event types, docs/push-notifications.md) use the same
staging table and watermark but never reach the outbox or the event list: the relay's commit
turns each into `push_job` rows for the person's devices in the same transaction. Unlike the
other events, a push row is skipped (not an error) when staging is full or the audience is
off, so it never fails the originating transaction.

## Retention and backfill

The outbox retains history for cursor backfill for up to 30 days from relay
ingestion, capped at 1,000,000 rows installation-wide. It is immutable except
for automatic prefix pruning. Overflow removes oldest sequences, potentially
shortening backfill below 30 days. The durable pruned_through watermark never
decreases. SQLite reuses freed pages; this bounds retained rows but does not
shrink an already larger database file. No automatic VACUUM or session
database filesystem operation is introduced.

An expired cursor gets HTTP 410 with error=cursor_expired, pruned_through,
earliest_seq, latest_seq and resume_since. Clients must acknowledge the gap
explicitly before resuming at resume_since; do not silently skip history.
A connected SSE stream that falls behind emits cursor_expired and closes.
The dispatcher in Phase 2 must reconcile retention with pending deliveries;
a slow consumer cannot claim unlimited historical retention.

## HTTP API

Paths use the existing /api/v3 API prefix. The two read routes also have
/admin/events and /admin/events/stream aliases with identical authentication.
- GET /api/v3/admin/events?since=0&limit=200&wait=30
- GET /api/v3/admin/events/stream?since=0&limit=200

since is a nonnegative signed 64-bit cursor; limit is 1–200; wait is 0–30
seconds. Unknown parameters and malformed bounds fail validation.
Long-poll returns events in ascending sequence with next_seq, latest_seq,
earliest_seq, pruned_through, has_more and retention_seconds. An empty timeout
preserves the cursor. Reading never consumes or acknowledges shared events.
SSE sends event type, sequence id and the same event envelope; Last-Event-ID
resumes from the greater of the supplied cursor and header. Heartbeats are
15 seconds; streams reconnect after at most one hour. Server shutdown closes
pollers and streams. Reconnect with the last fully handled sequence.

Browser access requires a current installation administrator cookie. Machine
access uses a separate events:read bearer credential, bound to its issuing
administrator and account generation, with an explicit expiration. This
credential cannot read conversations, submit messages, mutate configuration,
issue another token or approve tools. Role loss, account revocation, generation
changes, expiry and explicit token deletion stop access. Waiters and streams
recheck authorization while connected.

Browser-admin credential management (existing CSRF rules apply):
- POST /api/v3/admin/event-readers with expires_in (60 seconds–90 days):
  return a random token once, ID, expiry and events:read scope.
- GET /api/v3/admin/event-readers: redacted credential metadata only.
- DELETE /api/v3/admin/event-readers/{id}: idempotent revocation.

At most 64 issued reader records are retained; revoke unused records to free
capacity. Each credential has at most four combined event-feed connections;
each account at most eight and this installation's single API process at most
64. Excess requests receive HTTP 429. Disconnect, cancellation and stream drop
release capacity. Multiple API replicas would require shared admission before
these installation-wide bounds could be claimed.

## Storage ownership and rollback

notification_outbox, notification_relay, notification_retention and
notification_reader: belong to the application plane. notification_stage and
notification_emitted belong to the originating user plane. The source session
supplies the immutable agent binding. Cross-plane replication exports only the
fixed safe projection. Version-1 schema creation is additive and idempotent;
no existing encrypted event/chat/run tables are replaced or backfilled.
Existing private events and chat SSE retain their original contracts.

The protected broker captures source, runs locked tests, builds and deploys
the candidate. Preserve stopped rollback containers and required pre-migration
backups. Rollback leaves additive notification tables intact; an older binary
does not emit notifications while running. Never use older binaries' absence
of emission to claim continuous notification coverage. No live session database
is opened, queried, copied or decrypted outside authenticated Store/API paths.

## Acceptance

Disposable Rust tests cover transactional rollback, lifecycle emission,
duplicate receipts/publication, crash acknowledgement, retention and reopen,
paging/backfill, long-poll wakeup, SSE framing/reconnect, authorization,
read-only bearer scope/revocation and connection release. The full pinned
suite and broker image build must pass on unchanged inputs. Live acceptance
uses disposable development sessions, verifies persisted final replies and the
matching events, tests long-poll and SSE, rejects unauthenticated reads and
confirms connection caps and reader revocation through authenticated APIs.

Phase 2, subscriptions and signed delivery, is built as the optional Outbound
Notifications package (`src/plugin_packages/outbound_notifications`, its README has
the contract; install from Admin > Modules, `docs/removable-modules.md`). Automation's
`event_subscribe`, `event_unsubscribe`, `list_event_subscriptions` and
`list_delivery_channels` tools exist under `abilities/Core/automation/tools`. Inbound
event sources and triggering agents remain outside this document.

## Per-session callbacks (stage 1)

A session can carry one signed HTTPS callback that receives run lifecycle
metadata. Callbacks are disabled by default: `enabled` is false and
`allowed_hosts` is empty in `config/notifications/callbacks.json`, so every
callback request is refused as unavailable until an administrator enables the
feature and names exact lower-case hostnames.

Creating a session with a `callback` object (`url`, optional `expires_in`) returns
the callback id, a one-time secret and its expiry in that creation response. The
secret is sealed at rest, never returned again and never logged; replaying the
creation receipt does not repeat it. The callback records the creating account's
generation and `auth_epoch` as a proxy fence, because the identity document has no
account-instance number; a changed generation, epoch, inactivity or role
revocation stops delivery.

Supported events are `run.completed`, `run.failed` and `run.waiting_approval`; the
relay enqueues them in the same application transaction that writes the outbox
row. Deliveries for one callback are ordered: an event waits while an earlier
event of the same callback is pending or sending. Each event gets at most
`max_attempts` attempts with the fixed backoff schedule, a 1 KiB bounded response
read, a timeout of at most 10 seconds, and no environment proxy or redirect. The
host resolves an allowlisted host once (`https::post` in `webagent-outside-agents-host`, shared
with the call-backs of outside agents) and uses only its IPv4 addresses; IPv6 answers
are ignored and never contacted. It refuses the attempt when there is no IPv4 address or
any of them is not globally routable (loopback, private, link-local, `100.64/10`), and pins
the connection to the checked addresses.

Bodies carry only event id, sequence, type, session id, run id, agent id,
lifecycle status, source timestamp and schema version - never message text,
prompts, tool arguments or results. `X-WebAgent-Signature` is
`v1=<hex HMAC-SHA256>` over `<timestamp>.<event_id>.<body>`; the timestamp is in
`X-WebAgent-Timestamp` and the event id in `X-WebAgent-Event-ID`.

A delivery interrupted by a restart is requeued once its sending claim is 60
seconds old, still inside the attempt bound. An exhausted attempt is recorded as
failed and counts toward `disable_after_failed_events`, which disables the
callback. Expired, deleted, revoked and disabled callbacks cancel their queued
deliveries; terminal rows are pruned after 30 days.

Owner routes (browser CSRF rules apply):
- GET /api/v3/sessions/{id}/callback: redacted status, expiry, delivery counts
  and the last 20 receipts (event type, status class, attempt, time).
- DELETE /api/v3/sessions/{id}/callback: idempotent; cancels queued deliveries.

Both answer 404 for another account's session and only ever read the caller's own
store. Settings: `config/notifications/callbacks.json`, described by
`config/notifications/callbacks.settings.json`.

Known limits (`crates/modules/notifications/host/callbacks.rs`):
- A credential without `auth_epoch` cannot create a callback (403). The owner fence is
  `generation` plus `auth_epoch`; if the identity document ever gains an account-instance
  number, the fence should move to it.
- `concurrency` (1–4) is validated, but the dispatcher is one sequential loop, so it bounds
  policy rather than parallelism.
- A stale `sending` claim is requeued after 60 seconds, so an attempt that is merely slow
  past its timeout can be sent twice; receivers should dedupe on `X-WebAgent-Event-ID`.

Index: docs/index.md — generated at release from this file's front matter; set status or summary at the top instead.
