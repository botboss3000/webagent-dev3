---
status: wip
summary: Broker steward design. An append-only coordination event log, a detector that turns stuck states into incidents, the Builds page Steward card, and a steward agent that clears broker-level blockers, messages owners of session-owned ones and opens fix tasks; it approves no cards.
---

# Broker steward

The build broker coordinates many sessions at once: their tasks, claims, checks, releases
and broker installs. When one of them stops moving (a claim held by an idle session, a
drained broker never resumed, a session waiting on a question nobody answers), other work
waits behind it with nothing to say why. The steward makes every wait visible and short:

1. An **event log** records each coordination event with the task, owning session, job and
   the exact gate, claim or path involved.
2. A **detector** checks rules against the log and the live broker state and opens an
   **incident** for each stuck state.
3. The **Steward card** on the Builds page shows open and recent incidents.
4. The **steward agent** clears blockers no session owns, messages the owner of every other
   blocker, and opens a broker task to fix each cause.

Build order: (1) event log and writers, (2) detector, incidents and card, (3) steward agent
and its unblock actions, (4) fix-the-cause tasks and incident history.

## 1. Event log

In progress (not released, broker task `broker-steward-event-log`).

`build-jobs/coordination/events.sqlite`, owned by the broker's service account (mode 0600,
WAL). Append-only: rows are never updated; rows older than 30 days are deleted hourly.

| Column | Meaning |
| --- | --- |
| `id`, `at` | Row id and Unix time |
| `kind` | One of the kinds below |
| `task` | Task label |
| `session_name`, `session_id` | The session owning the task (or the caller, for app events) |
| `job` | Broker job id |
| `detail` | JSON, at most 16 KB (a longer one keeps a bounded head and `truncated: true`) |

The code lives in `build-service/ownership.py` (`EventLog`, `job_events`), not a new module,
because a broker install runs the previously installed installer, which copies only the
modules it already lists. Writing the log never fails the operation that logged it.

### Kinds and writers

| Kind | Written by |
| --- | --- |
| `job_created`, `job_queued` (with `waiting_reason`), `stage_start`, `stage_end`, `job_terminal`, `job_status` (parked, needs_decision), `job_revoked` (with reason) | `Broker._save`, comparing each saved job with what it last logged; seeded at start so a restart logs only what recovery changes |
| `claim_requested`, `claim_granted`, `claim_waited` (each holder's task, session and scopes), `claim_released` | The scheduler's wrapper around the claim store |
| `note_posted`, `note_cleared` | `BoardClient` in the scheduler (every note the broker posts or removes) |
| `wait_cycle` | Housekeeping, when a queued task's wait cycle appears or changes |
| `maintenance_drain`, `maintenance_resume`, `broker_restart` | The broker |
| `install_requested`, `install_refused` (every holder, no truncation), `install_merged`, `install_done` | `lifecycle.py`, through the spool |
| `timer_heartbeat` | `docker_retention.py` (docker-disk-guard, every 15 min) and `artifact_prune.py`, through the spool |
| `approval_opened`, `approval_decided` (who, how long), `turn_needs_input`, `provider_error_stop` | The app, through the `steward_event` request |
| `steward_action` | The `steward_action` request, with the incident id |

**Spool.** Root-run scripts never open the SQLite file: a root-owned journal would lock the
broker out. Each writes one JSON file into `coordination/events-spool/` (created by the
broker), opening every folder without following links, creating the file exclusively and
giving it the folder's owner. Once a minute, beside `stall_watch`, the broker records and
deletes the spool files; unknown kinds, bad files and links are dropped unrecorded.
Installer events start with the install after the one that ships them.

**App events.** `steward_event` is open to any app caller. The broker names the session from
the caller's trusted identity (never from the request) and attaches its open task. Turn and
provider-error events from a session owning no open task are dropped. Detail is at most 4 KB.

**Not logged yet:** notes posted straight to the board service while the broker is down,
keepalive-type units other than the two cleanup timers, and the supply-chain scan timer.

### Reading

`broker_events` (administrators only): `since`, `kind`, `task_id`, `job_id`, `session_id`,
`limit` 1-200 (default 50), `offset`. Returns newest-first `events`
(`id, at, kind, task, session_name, session_id, job, detail`), `next_offset`, `has_more` and
`retention_days`. Works while the broker is drained. The Host Admin tool of the same name
calls it.

## 2. Detector and incidents

Planned.

The detector runs on each new event and once a minute. Thresholds live in the scheduler JSON
config's `steward` section (`build-service/scheduler-defaults.json`).

| Rule id | Opens when | Default |
| --- | --- | --- |
| `wait_other` | A job waits on anything other than the build slot or the Rust compile token | > 5 min |
| `queued_idle` | A job stays queued while the broker is not busy | > 3 min |
| `revoked_not_terminal` | A job is revoked or its lease expired but it is not terminal | immediately |
| `needs_input` | A session owning an open task waits on its user with no reply | > 5 min |
| `approval_waiting` | An approval card waits undecided | > 10 min |
| `install_refused` | A broker install is refused | immediately |
| `stage_stalled` | A stage passes its p95 with no progress | the monitor's `stall_watch` rule |
| `timer_missed` | A timer's heartbeat is missing | 2 periods |
| `provider_error` | A run stops on a provider error while its session owns an open task | immediately |

An incident is keyed by rule and task (or timer). An event with the key of an open incident
adds to it instead of opening another. An incident closes when its condition clears. A closed
incident that recurs within 24 hours reopens and counts a repeat.

`broker_incidents` (administrators only): `state` open, closed or all (default open), `since`,
`limit` 1-100, `offset`. Returns `incidents` (`id, key, rule, task, timer, state, opened_at,
updated_at, closed_at, repeats, summary, waiting_on_user, detail`) and `summary` (`open,
longest_wait_seconds, runs_active, waiting_on_user, repeats_by_rule`).

## 3. Steward card on the Builds page

In progress (not released, broker task `steward-builds-card`).

The Builds page reads a `steward` key from the build dashboard: `summary` (`open`,
`longest_wait_seconds`, `runs_active`, `waiting_on_user`), `open` and `recent_closed`
incidents, and `repeats` per rule. The card shows:

- a top line: open incidents, longest current wait, steward runs active;
- open incidents: what is blocked, by what (task and owning session), for how long, what the
  steward did, and a link to its chat;
- incidents closed in the last 24 hours: cause, time lost, and the fix task with its release
  and commit;
- items waiting on the user, highlighted;
- a repeat counter per rule.

Rows stack at phone width and form a table on desktop. Until the detector ships, the
dashboard has no `steward` key and the card stays hidden.

## 4. The steward agent

Planned (agent and ability scaffold in broker task `broker-steward-ability-docs`; unblock
actions not built).

An in-app Administrator agent with the `broker_steward` ability (its primary skill) and the
Host Admin tools `broker_events`, `broker_incidents`, `steward_action` and `build_work`. Its
model and backup model are assigned by the user. It edits no code and approves no cards.

### What it does, by who owns the blocker

**Blockers no session owns: the steward acts itself.** These have no approval card; they are
what the steward resolves with its own tools, then it fixes the cause or opens a task for an
agent to fix it.

| Blocker | Action |
| --- | --- |
| Maintenance left drained with no install running | `build_work` `maintenance` `resume` |
| A check dropped by a broker restart | Resubmit it (planned action) and tell its owner |
| A stopped cleanup timer | Run it again (planned action) |
| A job queued while the broker is idle | Unstick it (planned action) |

**Blockers a session owns: the steward messages only.**

| Blocker | Message |
| --- | --- |
| A session waiting on its user while it owns an open task | A message to that session to continue, offering the option that removes the wait |
| A claim wait | A board note on the holder's task naming the waiter and claim |
| An install refused over another task's uncommitted change | A note to both owners |
| A run stopped on a provider error | A message to the user |

**Fixing the cause.** For a repeating rule the steward opens one broker task per cause, with
the cause, the incident and its event evidence, the test that must fail without the fix and
the doc to update. A working agent makes the change; the steward edits no code.

### Approvals

The steward approves no approval cards. Broker installs are approved by the user on the Host
Admin page, which has its own auto-approval time window. Checks, tests, maintenance resume
and stopped timers have no approval cards.

### Never

- force an install over another task's change;
- cancel, abandon or take over another session's task;
- change any agent's model or backup model;
- touch production.

Every steward act calls `steward_action` (`incident_id`, `action` `note_owner` or `record`,
`reason` 1-500, optional `target_task_id`), which logs a `steward_action` event with the
incident id; `note_owner` also posts the board note. Planned.

## Open decisions

- The steward's model and backup model (the user assigns them).
- Detector thresholds: the defaults above until tuned.
