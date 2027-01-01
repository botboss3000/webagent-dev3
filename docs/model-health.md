---
status: living
covers: crates/modules/models/src/health.rs, crates/modules/models/src/health_settings.rs, crates/modules/models/src/api/health.rs, crates/modules/engine/src/runtime/model_health.rs, crates/modules/engine/src/usage_ledger.rs, crates/store-host/src/model_notices.rs, crates/modules/notifications/src/push/model.rs, web/components/models/model-table.js, web/pages/notifications/notifications-page.js, config/models/model-health.json, config/models/model-health.settings.json
summary: Shared model health records, inactive model skipping, failure rules, the probe schedule, in-app notices and model-problem push
---

# Model health

One shared health record per model target tells every agent and every session whether a model is
active. An inactive model is skipped by new calls until a probe or a credential change clears it.
This page describes the record, the failure rules, the probe schedule and its live settings.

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

A probe schedule starts from the failure: by default 5, 15, 30 and 60 minutes after it, then
hourly, up to 24 hours. The live settings file changes these times and the window (see
Configuration below). The pure schedule and record transitions (`probe_succeeded`, `probe_failed`)
check the record version, so an older probe result cannot clear a later failure. A manual check
does not move the automatic schedule. A record keeps its outage start (`outage_since`) apart from
its latest failure time (`since`): a further failure while the model is still inactive restarts
the probe schedule but keeps the same outage, so notices and pushes stay one per outage.

## Configuration

`config/models/model-health.json` is read live (`webagent_models::health_settings`, listed in
`live-files.json` and the settings catalog); descriptors are in `model-health.settings.json`. An
edit that does not validate is refused and the last good version stays in use; a file that was
never readable gives the defaults below, which match the shipped file.

| Setting | Default | Meaning |
| --- | --- | --- |
| `probe.schedule_minutes` | `[5, 15, 30, 60]` | Minutes after a failure for each early probe; 1 to 12 increasing values |
| `probe.repeat_minutes` | `60` | Minutes added between probes after the list is used up |
| `probe.window_hours` | `24` | Hours after a failure after which automatic probes stop |
| `probe.output_tokens` | `16` | Output token limit of one probe call |
| `probe.timeout_seconds` | `60` | Time limit of one probe call |
| `probe.max_parallel` | `2` | Most probes that run at the same time |
| `probe.jitter_percent` | `10` | Most extra wait as a percent of the probe offset |
| `probe.jitter_max_seconds` | `60` | Longest extra wait |

## Background probe worker

One server-wide worker (`engine/src/runtime/model_health.rs`, spawned by the loop scheduler)
probes due inactive targets. A lease row (`model_health_worker`) lets only one process probe at a
time. Each tick it reads the targets of every non-stopped agent's published roster (including
catalog backups), takes only due inactive targets, claims targets with their version and a target
lease, and sends one tiny real call through the normal transport with no tools, the configured
output cap and timeout, up to `probe.max_parallel` probes at once (manual checks first). A probe
result is applied only when the record version still matches; a newer failure ignores an older
result. Jitter of up to `probe.jitter_percent` percent of the offset (at most
`probe.jitter_max_seconds`) spreads probes that failed together. Deleted, revoked or unauthorized
targets are skipped.

A probe that succeeds clears the record (active again); new runs then use the model again. A
failed probe records its last check and moves the automatic schedule on. After `probe.window_hours`
the model stays inactive with no more automatic probes until a credential or connection change
(which clears the record, so the next call uses the model again) or a manual check.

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
  "catalog credit used up" and has no Check now or Clear button. No probe starts and no health
  record is written for it. For the payer, the words that say what opens it stand there instead of the
  badge ([billing.md](billing.md#what-people-see)).
- A catalog row that is for administrators only while the agent's owner is none
  ([billing.md](billing.md#models-for-administrators-only)) is shown inactive with the reason "Not available for this
  account", without Check now or Clear. The server refuses a check of it, from this page and from
  a notification (`probe_closed`). The picker leaves such a model out of a run's plan like a refused one, and a refused
  call never marks it. The automatic schedule still probes it: its record belongs to the
  administrators' agents that use it.

## In-app notices

When a model becomes inactive, the probe worker syncs the shared `model_health_notice` table and
the per-user notices (`store-host/src/model_notices.rs`). Each audience gets one notice entry per
outage (`model_health:<outage>:<target>` reference), with the model's name and reason:

- an own model: its connection owner;
- a catalog model: every active administrator;
- while an agent has no healthy model left: also that agent's owner and active Operators.
  If any other listed model of the agent is active, they are not told about this outage.

While one of an owner's agents is stopped, that owner's own-model entries stay open.

An open entry names the agents the problem affects: those with the model in their list that the
reader owns or operates, at most 10 by name and the rest as a number (`agents`, `agents_more`).

The notice kinds are `model_inactive` (warning, action `check_model`), `model_recovered` (info,
read) and `model_closed` (info, read, no action). Recovery updates the same entry in place and
marks it read; an agent-owner entry stays until the catalog model itself recovers. Deleted,
revoked and unused models close the entry with the reason and remove the Check now action; a
target is left open for the next tick when its agent catalog could not be read, so it is never
closed as deleted by mistake. Delivered recovered and closed notice rows are deleted after 7
days, and rows of deleted accounts are removed. The
Notifications page labels these kinds "Model inactive", "Model recovered" and "Model closed", and
shows **Check now** on an inactive entry. Whether a person sees model problems there and gets them on
their phone is their choice ([agent-notifications.md](agent-notifications.md)). `POST /api/v3/notices/check` with `{"id": <notice id>}`
works for anyone who received the entry and asks for the same one-at-a-time probe as the Models
page; the endpoint is closed to other notice kinds. A model that recovers, or a record cleared
with Clear, also ends its open entry.

### Model problem push

The `push.model` push is sent only for a new outage, when the notice entry is first created, and
never for recovery. Each device of the person whose "Model problem" switch is on gets one job per
outage; the switch is on by default for existing and new devices. The sender posts "Model
problem: <name> is not working." only while the outage is still open with the same start time and
within the normal hourly limit. See `docs/push-notifications.md`.
