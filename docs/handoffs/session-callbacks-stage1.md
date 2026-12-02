# Handoff: per-session callbacks (stage 1)

Adds one signed HTTPS callback per session for run lifecycle metadata. Shipped
disabled by default; no UI, no webhook subscriptions and no Automation delivery
channels yet.

## What shipped

- Settings and descriptors: `config/notifications/callbacks.json` (disabled,
  empty allowlist, six attempts, fixed backoff `[10, 60, 300, 900, 3600]`, 10 s
  timeout, concurrency 4, disable after 10 failed events) and
  `config/notifications/callbacks.settings.json`, both registered in
  `config/configuration/settings-catalog.json`.
- Rules (pure): `crates/modules/notifications/src/callbacks.rs` - settings
  parsing/validation that fails closed, expiry bounds, secret generation, the
  `timestamp.event_id.body` signing message, retry schedule, receipt status class.
- Storage (application plane): `crates/modules/notifications/src/callback_storage.rs`
  - callback and delivery tables, capacity/expiry enforcement, enqueue inside the
  relay transaction, ordered claim, attempt recording, auto-disable, stale-claim
  recovery, revocation, deletion, retention pruning, redacted receipts.
- Relay: `crates/modules/notifications/src/outbox.rs` creates callback tables with
  the outbox schema, enqueues only `run.completed`, `run.failed` and
  `run.waiting_approval`, and prunes callback rows.
- Host adapter: `crates/modules/notifications/host/callbacks.rs` - permission and
  policy validation, one-time secret, owner-scoped GET/DELETE, dispatcher,
  re-authorization before every attempt, DNS pinning with public-address
  enforcement, signing headers, bounded response read.
- Session creation: `crates/modules/chat/host/api/sessions.rs` validates the
  callback before any write, bypasses empty-draft reuse for callback creations,
  and returns the secret once.
- Routes: `src/api/user.rs` (`GET`/`DELETE /api/v3/sessions/{id}/callback`,
  owner-scoped) and the existing session-creation routes.
- Signing primitive: `webagent_accounts::hmac_sha256` (HMAC-SHA256 over the
  account crate's existing `ring` dependency), so no new crate or lockfile entry
  was added.

## Security model

- Creation requires an active administrator using a person or messaging-bearer
  credential of the same account whose store is being written.
- Destination: HTTPS, port 443, no embedded credentials or fragment, exact
  lower-case hostname from the allowlist, every resolved answer globally
  routable, connection pinned to the checked addresses, no environment proxy and
  no redirect following.
- Signing: `X-WebAgent-Signature: v1=<hex HMAC-SHA256>` over
  `<timestamp>.<event_id>.<body>`, with `X-WebAgent-Timestamp` and
  `X-WebAgent-Event-ID`. The secret is sealed at rest, returned once, and never
  logged or exposed by status/receipt routes.
- Bodies contain lifecycle metadata only; no conversation text, prompts, tool
  arguments or results.
- Every attempt re-checks the account (active, administrator, generation,
  `auth_epoch`) and the session record through the owner's own store before
  sending; a failed check revokes the callback and cancels its queue.

## Assumptions and known limits

- `Identity` exposes `generation` and optional `auth_epoch`, but no
  account-instance number. The callback stores `generation` in
  `owner_instance` and compares it together with `auth_epoch`. This is a proxy
  fence: if a future stage adds a numeric instance, migrate to it.
- `auth_epoch` is required at creation; a credential without it is refused.
- Delivery concurrency is configured (max 4) but the dispatcher is a single
  sequential loop, so the setting currently bounds policy rather than parallelism.
- Interrupted sends are recovered after 60 seconds of a stale `sending` claim;
  a genuinely slow attempt beyond its timeout is therefore retried.
- Webhook subscriptions, Automation delivery channels, Identity UI and event
  fan-out beyond the three run events remain stage 2 work.

## Verification

- Unit tests: settings fail closed and reject wildcard/uppercase hosts; expiry
  and retry bounds; signing-message construction; secret shape; status classes.
- Host tests: URL policy (scheme, port, credentials, fragment, subdomain, size,
  disabled settings) and public-address enforcement (loopback, `100.64/10`,
  IPv4-mapped private, multicast, empty).
- Storage test: an interrupted `sending` claim is requeued inside the attempt
  bound, and an exhausted claim becomes `failed` and disables the callback.
- Accounts test: `hmac_sha256` against the RFC 4231 test vector.

## Files

`config/configuration/settings-catalog.json`, `config/notifications/callbacks.json`,
`config/notifications/callbacks.settings.json`,
`crates/modules/notifications/{Cargo.toml,src/callbacks.rs,src/callback_storage.rs,src/lib.rs,src/outbox.rs,src/outbox_tests.rs,host/api.rs,host/callbacks.rs}`,
`crates/modules/accounts/src/{lib.rs,tests.rs}`,
`crates/modules/chat/host/api/sessions.rs`, `crates/platform/src/{lib.rs,egress.rs}`,
`src/api/mod.rs`, `src/api/user.rs`, `docs/{index.md,outbound-notifications.md,session-creation.md}`.

The worker crate was left exactly as published: the shared `public()` refactor was
optional, and changing the worker's dependencies broke the offline dependency
cache. The callback's public-address rule lives in the root host adapter and
`crates/platform/src/egress.rs`.

Index: docs/index.md
