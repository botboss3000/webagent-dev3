---
status: living
covers: crates/modules/models/src/health.rs, crates/modules/engine/src/runtime/model_health.rs, crates/modules/engine/src/usage_ledger.rs
summary: Shared model health records, inactive model skipping, failure rules and the probe schedule
---

# Model health

One shared health record per model target tells every agent and every session whether a model is
active. An inactive model is skipped by new calls until a probe or a credential change clears it.
This page describes the record, the failure rules and the probe schedule.

## Targets and records

- An **own model** target is its connection plus its upstream model (`own<sep><connection_id><sep><upstream_model>`).
  Two entries that use the same connection and upstream model share one record.
- A **catalog model** has one global record shared by all users (`catalog<sep><entry_id>`).
- Records live in the shared application database (`model_health` table); they hold no credentials.
- A record holds active or inactive, the reason (`quota_exhausted`, `invalid_credentials`,
  `model_unavailable`, `transient`), the start time, automatic probe attempts, the next probe time,
  the last check time, the probe lease and a version.
- Code: `crates/modules/models/src/health.rs`.

## When a model becomes inactive

Only a provider failure of a new model call marks it, and never after part of the reply has
started or while a tool effect is uncertain.

| Failure | Inactive |
| --- | --- |
| Quota used up | At once |
| Key rejected | At once |
| Model not found / unavailable | At once |
| Temporary (timeout, connection, 5xx, stream stall) | Only after its same-model retries are used up |
| Malformed request, policy refusal, context limit, cancel, protocol error | Never |
| Billing or catalog refusal (`CatalogBlocked`) | Never; those stay per owner |

When the connection is deleted, revoked, re-keyed or its transport or owner changes, all own-model
records for that connection are cleared. Failures are recorded from the chat failure path
(`trusted_model_failure`) and the media lane (`lane_answer_gated`).

## Picker

`pin_model_plan` (`models/src/runtime.rs`) is the shared picker. It drops inactive targets from the
resolved ladder in order, so an inactive primary gives way to the first active backup. When every
candidate is inactive the ladder stays as resolved, so the run keeps the existing automatic resume
and Resume button. Runs already on a backup stay there until they end; runs started after recovery
use the active primary again.

## Probe schedule

A probe schedule starts from the failure: 5, 15, 30 and 60 minutes after it, then hourly, up to
24 hours. The pure schedule and record transitions (`probe_succeeded`, `probe_failed`) check the
record version, so an older probe result cannot clear a later failure. A manual check does not
move the automatic schedule. ## Background probe worker

One server-wide worker (`engine/src/runtime/model_health.rs`, spawned by the loop scheduler)
probes due inactive targets. A lease row (`model_health_worker`) lets only one process probe at a
time. Each tick it reads the targets of every non-stopped agent's published roster (including
catalog backups), takes only due inactive targets, claims one target at a time with its version
and a target lease, and sends one tiny real call through the normal transport with no tools and a
short output cap. A probe result is applied only when the record version still matches; a newer
failure ignores an older result. Jitter of up to 10 % of the offset (at most 60 s) spreads probes
that failed together. Deleted, revoked or unauthorized targets are skipped.

A probe that succeeds clears the record (active again); new runs then use the model again. A
failed probe records its last check and moves the automatic schedule on. After 24 hours the model
stays inactive with no more automatic probes until a credential or connection change (which clears
the record and probes at once) or a manual check.

### Probe usage

An answered own-model probe counts like a normal model call for the connection owner: tokens,
cost and a daily call in `usage_daily` (only answered calls count). An answered catalog-model
probe counts for no user's limit or billing and is stored as platform usage (`scope=platform`).
Code: `usage_ledger::record_probe`.
