---
status: living
covers: crates/modules/models/src/health.rs, crates/modules/models/src/api/health.rs, crates/modules/engine/src/runtime/model_health.rs, crates/modules/engine/src/usage_ledger.rs, crates/store-host/src/model_notices.rs, crates/modules/notifications/src/push/model.rs, web/components/models/model-table.js, web/pages/notifications/notifications-page.js
summary: Shared model health records, inactive model skipping, failure rules, the probe schedule, in-app notices and model-problem push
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
records for that connection are cleared and its open notices are closed with the reason
(`deleted`, `revoked` or `changed`). Failures are recorded from the chat failure path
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
move the automatic schedule. A record keeps its outage start (`outage_since`) apart from its
latest failure time (`since`): a further failure while the model is still inactive restarts the
probe schedule but keeps the same outage, so notices and pushes stay one per outage.

## Background probe worker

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
the record, so the next call uses the model again) or a manual check.

### Probe usage

An answered own-model probe counts like a normal model call for the connection owner: tokens,
cost and a daily call in `usage_daily` (only answered calls count). An answered catalog-model
probe counts for no user's limit or billing and is stored as platform usage (`scope=platform`).
Code: `usage_ledger::record_probe`.

## Models page status and controls

Every Models page (Account > My models, the agent Models page and the admin Model Catalog) gets
the same status data from the server: for each entry, active or inactive, the reason, whether a
check is running, whether the caller may Clear it, and the agent's working backup when the entry
is inactive. The account endpoint, the agent catalog endpoint and the admin catalog endpoint
include it as `health` by entry id. Code: `health_view`, `admin_health_view` in
`models/src/health.rs` and `models/src/api/health.rs`.

- An inactive row shows an **Inactive** badge with the reason (quota used up, key rejected, model
  not found, temporary error). On an agent Models page it also says `backup in use: B` when another
  model in that agent's ladder is active.
- **Check now** (`POST /models/health/check`) asks for one manual probe at once. Anyone who can
  read that Models page may press it. The model stays inactive until the probe succeeds; a failed
  manual check does not move the automatic schedule.
- **Clear** (`POST /models/health/clear`) is shown only to the connection owner (an administrator
  for catalog models). It drops the inactive record and asks for one probe at once.
- While a probe is running or waiting, the row shows **Checking…** and the Check now and Clear
  buttons are disabled. A manual probe request is held in `model_health_probe_request` and claimed
  by one worker.
- A catalog row whose owner has no catalog credit or plan is shown inactive with the reason
  "catalog credit used up" and has no Clear button. No health record is written for it.

## In-app notices

When a model becomes inactive, the probe worker syncs the shared `model_health_notice` table and
the per-user notices (`store-host/src/model_notices.rs`). Each audience gets one notice entry per
outage (`model_health:<outage>:<target>` reference), with the model's name and reason:

- an own model: its connection owner;
- a catalog model: every active administrator;
- while an agent has no healthy model left: also that agent's owner and active Operators.
  If any other listed model of the agent is active, they are not told about this outage.

The notice kinds are `model_inactive` (warning, action `check_model`), `model_recovered` (info,
read) and `model_closed` (info, read, no action). Recovery updates the same entry in place and
marks it read; an agent-owner entry stays until the catalog model itself recovers. Deleted,
revoked and unused models close the entry with the reason and remove the Check now action; a
target is left open for the next tick when its agent catalog could not be read, so it is never
closed as deleted by mistake. Delivered recovered and closed notice rows are deleted after 7
days, and rows of deleted accounts are removed. The
Notifications page labels these kinds "Model inactive", "Model recovered" and "Model closed", and
shows **Check now** on an inactive entry. `POST /api/v3/notices/check` with `{"id": <notice id>}`
works for anyone who received the entry and asks for the same one-at-a-time probe as the Models
page; the endpoint is closed to other notice kinds. A model that recovers, or a record cleared
with Clear, also ends its open entry.

### Model problem push

The `push.model` push is sent only for a new outage, when the notice entry is first created, and
never for recovery. Each device of the person whose "Model problem" switch is on gets one job per
outage; the switch is on by default for existing and new devices. The sender posts "Model
problem: <name> is not working." only while the outage is still open with the same start time and
within the normal hourly limit. See `docs/push-notifications.md`.
