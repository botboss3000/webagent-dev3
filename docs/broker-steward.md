---
status: wip
summary: Broker steward design. An append-only coordination event log, a detector that turns stuck states into incidents, the Builds page Steward lane, and a steward agent that clears broker-level blockers, messages owners of session-owned ones and opens fix tasks; it approves no cards.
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
3. The **Steward lane** on the Builds page shows open and recent incidents.
4. The **steward agent** clears blockers no session owns, messages the owner of every other
   blocker, and opens a broker task to fix each cause.

Build order: (1) event log and writers, (2) detector, incidents and card, (3) steward agent
and its unblock actions, (4) fix-the-cause tasks and incident history.

## 1. Event log

Current (broker task `broker-steward-event-log`, commit `633c2bd5`). The app-side writers and
the steward tools are current (broker task `steward-app-tools-and-writers`, release job
`14cce4c6`); they belong to the `broker_steward` ability.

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
`retention_days`. Works while the broker is drained. The `broker_steward` tool of the same name
calls it (release job `14cce4c6`).

## 2. Detector and incidents

Current (broker task `broker-steward-detector`, commit `5a82edff`; the `check_dropped` rule
since broker task `broker-steward-unblock-actions`, commit `22189abd`).

`Broker.steward_detect` runs the rules (`ownership.detect`) once a minute, after the spool
ingest beside `stall_watch`, and after each recorded app `steward_event`. It holds the broker
lock only to copy the open jobs and live tasks. The rules read queued, running and revoked jobs
plus the last two days of events (seven for timer heartbeats). Thresholds live in the
scheduler JSON config's `steward` section (`build-service/scheduler-defaults.json`); an
installation may override single keys, each bounded by `config.STEWARD_LIMITS`.

| Rule id | Opens when | Config key (`steward.`) | Default |
| --- | --- | --- | --- |
| `wait_other` | A queued job has a `waiting_reason` (a queue hold), or a live task's `claim_waited` has no later grant or release; build-slot and compile-token waits never count | `wait_other_seconds` | 300 (> 5 min) |
| `queued_idle` | A job stays queued while the broker is not busy | `queued_idle_seconds` | 180 (> 3 min) |
| `revoked_not_terminal` | A job is revoked but not finished (a job that ended `stale` is finished) | `revoked_not_terminal_seconds` | 0 (immediately) |
| `needs_input` | A session owning a live task ended its turn needing input and has done nothing since | `needs_input_seconds` | 300 (> 5 min) |
| `approval_waiting` | An `approval_opened` has no matching `approval_decided` (matched on `approval_id`, `card_id`, `request_id`, `action_id`, `call_id` or `id`) | `approval_waiting_seconds` | 600 (> 10 min) |
| `install_refused` | A tree's last install event is a refusal and its task is live | `install_refused_seconds` | 0 (immediately) |
| `stage_stalled` | A running job shows no progress for `STALL_SECONDS` (900, the monitor's `stall_watch` rule) | none | 900 s |
| `timer_missed` | A timer's last heartbeat is older than this many periods of its `period_seconds` (else `timer_default_period_seconds`) | `timer_missed_periods` | 2 periods |
| `provider_error` | A session owning a live task stopped on a provider error and has done nothing since | `provider_error_seconds` | 0 (immediately) |
| `check_dropped` | A broker restart interrupted a check before any effect, and it is still its open, live task's latest check (nothing reruns it on its own) | `check_dropped_seconds` | 0 (immediately) |

"Done nothing since" means no later `job_created`, `claim_requested`, approval, turn or
provider-error event from that session. Other `steward` keys: `timer_default_period_seconds`
(86400, for heartbeats without a period), `reopen_window_seconds` (86400; a closed incident
recurring within it reopens), and the run keys in section 4 (`max_runs`, `retry_seconds`).

Incidents live in the `incidents` table of `events.sqlite`, keyed by rule and task (or timer,
or session for an approval with no task). A finding with the key of an open incident updates
it instead of opening another. An open incident with no finding closes. A closed incident that
recurs within `reopen_window_seconds` reopens and counts a repeat; otherwise a new incident
opens. Closed incidents are deleted with the events after 30 days.

`broker_incidents` (administrators only): `state` open, closed or all (default open), `since`,
`limit` 1-100, `offset`. Returns `incidents` (`id, key, rule, task, timer, state, opened_at,
updated_at, closed_at, repeats, summary, waiting_on_user, detail`) and `summary` (`open,
longest_wait_seconds, runs_active, waiting_on_user, repeats_by_rule`).

## 3. Steward lane on the Builds page

Current (broker task `steward-builds-card`, commit `a7f38deb`; `web/admin/pages/builds/steward.js`).

The Builds page reads a `steward` key from the build dashboard: `summary` (`open`,
`longest_wait_seconds`, `runs_active`, `waiting_on_user`), `open` and `recent_closed`
incidents, and `repeats` per rule. While something is open the page has a Steward lane:

- a chip per open incident with its kind and how long it has waited, those waiting on the user
  first and in red;
- a card per chip: the blocked task and its session, what the steward did, the way to that task's
  build, a link to the steward's chat, and **Clear**;
- the lane's name opens every card, with a small card first that has **Clear all**;
- under the page, folded as "Steward, last 24 hours": closed incidents with cause, time lost, and
  the fix task with its commit, and a repeat counter per rule.

Clear and Clear all call `POST /api/v3/admin/builds/steward/dismiss` with the incident ids shown
(broker request `steward_dismiss`, administrators only, 1-100 ids). They only take the incident off
the open list: the job, task and claim stay as they are. A dismissed incident closes when its
cause ends, and shows again if a later occurrence begins.

The dashboard has carried the
`steward` key since the detector release (commit `5a82edff`); `runs_active` reads 0 until
steward runs exist (section 4).

## 4. The steward agent

Current, except steward run launch (Planned, below). The `broker_steward` ability is ready and
owns the tools `broker_events`, `broker_incidents` and `steward_action`, which are current
(broker task `steward-app-tools-and-writers`, release job `14cce4c6`); the Steward agent is
created by an administrator on the Agents page and started by hand in a chat. The unblock
actions `resubmit_check` and `kick_queue` and the `check_dropped` rule are current (broker
task `broker-steward-unblock-actions`, commit `22189abd`); `link_fix` and incident history are
current in the broker (broker task `broker-steward-fix-history`, commit `500b46e6`).

An in-app Administrator agent with the `broker_steward` ability (its primary skill and its
tools `broker_events`, `broker_incidents` and `steward_action`) and Host Admin `build_work`. Its
model and backup model are assigned by the user. It edits no code and approves no cards.

### Steward run launch and concurrency

Planned.

- **Trigger.** The detector asks for a steward run when an incident opens or reopens and has no
  `steward_action` yet. The minute tick asks again for an open incident whose last steward
  action is older than `steward.retry_seconds` (default 600).
- **Concurrency and dedupe.** At most `steward.max_runs` runs at once (default 1). One run per
  incident: an incident with a run active, or a steward action within `retry_seconds`, gets no
  new run. Requests beyond the limit wait; a run reads `broker_incidents` and handles every
  open incident without a recent action before it ends, so queued requests usually clear in
  the same run.
- **Session.** The app starts each run as a new session of the Steward agent, owned by the
  administrator who owns the agent, the way build audits launch their auditors. The session id
  is stored on each incident it handles (`steward_session_id`) and the card links to it. While
  the agent has no model assigned no run starts, and the card shows the incident as waiting on
  the user.
- **End.** A run ends with a short reply once each incident it took has a `steward_action`
  (acted, messaged, or fix task opened). A run that stops early leaves its incidents open;
  the next tick after `retry_seconds` may start another. `runs_active` counts running steward
  sessions.

### What it does, by who owns the blocker

**Blockers no session owns: the steward acts itself.** These have no approval card; they are
what the steward resolves with its own tools, then it fixes the cause or opens a task for an
agent to fix it.

| Blocker | Action |
| --- | --- |
| Maintenance left drained with no install running | `build_work` `maintenance` `resume` |
| A check dropped by a broker restart (`check_dropped`) | `steward_action` `resubmit_check`: queues a fresh copy of the check (new job id, `resubmitted_from` naming the old one) only while the task's draft still has the check's inputs and nothing else is pending for it, then posts a board note to the task's owner. A changed draft is refused; the steward uses `note_owner` so the owner runs the check again |
| A stopped cleanup timer (`timer_missed`) | Host Admin `unit_restart` for the timer's unit; the broker cannot restart root units |
| A job queued while the broker is idle (`queued_idle`) | `steward_action` `kick_queue`: runs the broker's queue once and reports where the job stands (`status`, and `waiting_reason` when a hold keeps it queued) |

`resubmit_check` and `kick_queue` act only on an open incident of their own rule, and each
call is logged as a `steward_action` event with the incident id, like `note_owner` and
`record`.

**Blockers a session owns: the steward messages only.**

| Blocker | Message |
| --- | --- |
| A session waiting on its user while it owns an open task | A message to that session to continue, offering the option that removes the wait |
| A claim wait | A board note on the holder's task naming the waiter and claim |
| An install refused over another task's uncommitted change | A note to both owners |
| A run stopped on a provider error | A message to the user |

**Fixing the cause.** For a repeating rule the steward opens one broker task per cause, with
the cause, the incident and its event evidence, the test that must fail without the fix and
the doc to update. A working agent makes the change; the steward edits no code. It then ties
the incident to that task with `steward_action` `link_fix` (`target_task_id` the fix task's
label, required and a known task). A reopened repeat keeps the link, so an incident that
repeats after its fix task released shows the fix did not hold.

### Incident history and fix tracking

Current in the broker (broker task `broker-steward-fix-history`, commit `500b46e6`). The agent
reaches it through its `broker_incidents` tool (release job `14cce4c6`).

- Each incident carries `waited_seconds` (its current occurrence) and `time_lost_seconds`
  (every occurrence: the broker adds each occurrence's wait to the incident's `lost_seconds`
  column when it closes, and the open one runs to now).
- Each incident carries `fix_task` (set by `link_fix`), `fix_task_state` (that task's
  status) and `fix_commit` (the commit of its latest completed release); the broker fills the
  last two when it answers `broker_incidents` and the Builds dashboard.
- `broker_incidents` takes optional `rule` and `task_id` filters. A `closed` or `all` page
  adds `history`: one row per rule over the same filters with `incidents`, `repeats`,
  `time_lost_seconds` and `with_fix_task`, most time lost first. The steward reads it before
  opening a fix task.
- An `events.sqlite` made before this release gains the `fix_task`, `fix_at` and
  `lost_seconds` columns in place when the broker opens it; its incidents are kept.

### Approvals

The steward approves no approval cards. Broker installs are approved by the user on the Host
Admin page, which has its own auto-approval time window. Checks, tests and maintenance
resume have no approval cards. A stopped root timer is restarted with a Host Admin
`unit_restart` request, which the Builds page decides under that same window, like a
broker install; the steward never decides it.

### Never

- force an install over another task's change;
- cancel, abandon or take over another session's task;
- change any agent's model or backup model;
- touch production.

Every steward act calls `steward_action` (`incident_id`, `action` `note_owner`, `record`,
`resubmit_check`, `kick_queue` or `link_fix`, `reason` 1-500, optional `target_task_id`),
which logs a `steward_action` event with the incident id and records the action on the
incident; `note_owner` also posts a board note (author `broker`) on the incident's task or
the target task. The broker request is current
(commit `5a82edff`, administrators only); the `steward_action` tool that calls it is
current (release job `14cce4c6`).

## Open decisions

- The steward's model and backup model (the user assigns them).
- Detector thresholds: the defaults above until tuned.
