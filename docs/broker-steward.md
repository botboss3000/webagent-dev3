---
status: current
summary: Broker steward design. An append-only coordination event log, a detector that turns stuck states into incidents, the Builds page Steward lane, and a steward agent that clears broker-level blockers, messages owners of session-owned ones and opens fix tasks; it approves no cards.
covers: build-service/ownership.py, build-service/scheduler-defaults.json, crates/modules/administration/src/steward.rs, crates/modules/administration/host/api/audit_watch.rs, web/admin/pages/builds/steward.js, abilities/Administrator/broker_steward/*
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
| `test_by_chance` | The broker test gate (`Broker.python_test_check`), for each test that failed once and then passed every rerun |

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
| `wait_other` | A queued job has a `waiting_reason` (a queue hold; jobs waiting for one task's broker install share one incident), or a live task's `claim_waited` has no later grant or release; a wait that ends by itself (another task's install or its release, or a check set aside for a release's memory) counts only after 30 minutes (`ORDINARY_WAIT_SECONDS`), but the undo of an install after the usual 5; build-slot and compile-token waits count only after 3 hours (`SLOT_WAIT_SECONDS`), as one incident for all such jobs; a job waiting for a queue pause set on purpose is never reported, since the pause ends at its own time | `wait_other_seconds` | 300 (> 5 min) |
| `queued_idle` | A job stays queued while the broker is not busy and no broker install holds or drains the queue | `queued_idle_seconds` | 180 (> 3 min) |
| `revoked_not_terminal` | A job is revoked but not finished (a job that ended `stale` is finished) | `revoked_not_terminal_seconds` | 0 (immediately) |
| `needs_input` | A session owning a live task ended its turn needing input and has done nothing since | `needs_input_seconds` | 300 (> 5 min) |
| `approval_waiting` | An `approval_opened` of a live task (or of a session with none) has no matching `approval_decided` (matched on `approval_id`, `card_id`, `request_id`, `action_id`, `call_id` or `id`) | `approval_waiting_seconds` | 600 (> 10 min) |
| `install_refused` | A tree's last install event is a refusal and its task is live | `install_refused_seconds` | 0 (immediately) |
| `stage_stalled` | A running job shows no progress for `STALL_SECONDS` (900, the monitor's `stall_watch` rule) | none | 900 s |
| `timer_missed` | A timer's last heartbeat is older than this many periods of its `period_seconds` (else `timer_default_period_seconds`) | `timer_missed_periods` | 2 periods |
| `provider_error` | A session owning a live task stopped on a provider error and has done nothing since | `provider_error_seconds` | 0 (immediately) |
| `check_dropped` | A broker restart interrupted a check before any effect, and it is still its open, live task's latest check (nothing reruns it on its own) | `check_dropped_seconds` | 0 (immediately) |
| `drain_left` | The broker is still drained long after an install began (`DRAIN_LEFT_SECONDS`) | none | 2700 s |
| `audit_question` | A queued release is held for the user's answer to its build audit; it waits on the user | `wait_other_seconds` | 300 (> 5 min) |
| `test_by_chance` | A broker test failed once and passed every rerun in the test gate (a release's, or a check of the gate) in the last 7 days, and its file has not changed since; one incident per test file, its detail lists the tests | none | at once |
| `release_fault` | A release failed in the broker's own code in the last 2 days (`broker_failures`), one incident per exception, file and function; not for a `ValueError`, which is how the broker refuses something in words | none | at once |
| `closeout_stuck` | A live release's closing step (commit, then free its files) was refused 3 times or more and its files stay reserved | none | at once |

"Done nothing since" means no later `job_created`, `claim_requested`, approval, turn or
provider-error event from that session. `test_by_chance` and `release_fault` also end when the task tied to the incident with
`link_fix` releases, until the same thing happens again. The last three rules, and the ones about installs, uncertain releases,
the host helper and the auditors, are found by `Broker` methods listed in `steward_detect`, not by `ownership.detect`. Other `steward` keys: `timer_default_period_seconds`
(86400, for heartbeats without a period), `reopen_window_seconds` (86400; a closed incident
recurring within it reopens), and the run keys in section 4 (`max_runs`, `retry_seconds`).

**What the broker clears itself.** After each detector pass `Broker.steward_auto` acts once per occurrence, with no agent:
a `check_dropped` check is queued again (`resubmit_check`; when the draft changed since, its owner gets a board note
instead) and a `queued_idle` queue is run once (`kick_queue`). Each act is a `steward_action` event and shows on the card.
Every other rule is only shown, or starts the Steward agent (section 4).

Three things that used to stop work no longer do, before any incident:

- **A broker test that fails by chance** no longer fails a release and so no longer undoes its install. The gate runs the test
  file again three times (`GATE_RERUNS`), the last time among the files it failed with; see `build-service/README.md` "Broker test
  gate". The incident makes the agent find out whether the test or the change it ran with is unreliable, and fix that.
- **A broker install, or its undo,** no longer keeps the whole queue stopped for checks it need not wait for: an undo puts all
  running checks back in the queue once no release runs, an install those that began less than 5 minutes ago
  (`_install_frees_checks`). They start over when the queue moves again.
- **A release whose exact files an earlier try committed** is closed even though later releases changed the same files or its
  dependencies (`release_commit_made`).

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
`steward` key since the detector release (commit `5a82edff`); `runs_active` counts the
steward runs that are not over (section 4).

## 4. The steward agent

Current. The `broker_steward` ability is ready and
owns the tools `broker_events`, `broker_incidents` and `steward_action`, which are current
(broker task `steward-app-tools-and-writers`, release job `14cce4c6`); the Steward agent is
created by an administrator on the Agents page, and started by the app or by hand in a chat. The unblock
actions `resubmit_check` and `kick_queue` and the `check_dropped` rule are current (broker
task `broker-steward-unblock-actions`, commit `22189abd`); `link_fix` and incident history are
current in the broker (broker task `broker-steward-fix-history`, commit `500b46e6`).

An in-app Administrator agent with the `broker_steward` ability (its primary skill and its
tools `broker_events`, `broker_incidents` and `steward_action`) and Host Admin `build_work`. Its
model and backup model are assigned by the user. It may write and check a broker fix in its own isolated task; it approves
no cards and releases nothing.

### Steward run launch and concurrency

The broker decides when a run is due and what it may do (`EventLog.queue_run`, `Broker.steward_run_refusal`); the app starts
the chat (`start_steward_launch` in `crates/modules/administration/host/api/audit_watch.rs`).

- **Trigger.** After each detector pass `EventLog.queue_run` queues a run for the longest-waiting open incident the broker
  could not clear itself. `STEWARD_RUN_AFTER` in `build-service/ownership.py` lists the rules that may start one and how long
  the incident must have been open, counted from when this occurrence opened and again from the broker's own act; how long its
  oldest job has queued does not count. A test that fails by chance and a release that failed on the broker's fault start one at once.
  `needs_input`, `approval_waiting`, `provider_error`, `uncertain_hold`, `helper_outdated`, `install_uncommitted`, `audit_paused`,
  `audit_question` and `late_audit_fault` never start one.
- **Limits.** `steward.max_runs` at once (default 1; 0 turns runs off), one run per occurrence of an incident, and
  `STEWARD_RUNS_PER_DAY` (6) in any 24 hours.
- **Agent.** The app makes the built-in agent `broker_steward` for this ([build-audit-modes.md](build-audit-modes.md#a-built-in-agent)). The `steward` role in the live setting `config/system/build-audit.json`. The Builds page no longer offers a choice: its Auditors row
  writes the saved id back unchanged, and the settings assistant does not offer it. The entry is missing until an agent is assigned.
  With no agent assigned no run is queued. Tools that reach another chat (starting, messaging or managing sessions, sub agents,
  delegation), `shell` and `host_admin` stay off for that agent: the limits below belong to the run's own chat only. Before each
  run the app checks every tool the agent can use against `RUN_TOOLS` (`crates/modules/administration/src/steward.rs`); with any
  other tool on, no run starts and the incident says which. A tool turned on while a run is going is not caught until the next.
- **Session.** The app polls `steward_pending`, opens a new chat of that agent, and `steward_ack` stores the chat id on the
  run and on the incident, so the card links to it. Only then does the app put the chat in Auto mode (user
  decision 2026-12-23: nobody is there to answer an approval card; a chat a person opens with this agent keeps asking) and
  send the first message. A second `steward_ack` with `sent` ends the pending state; a failure in between is retried in the same chat. The limits below therefore hold from
  the chat's first tool call, and stay on that chat after the run is over.
- **End.** A run is over when its agent (or anyone else) records an action on the incident, the incident closes or is cleared,
  or two hours pass. `runs_active` counts the runs that are not over.
- **What a run may do.** The broker refuses a run's chat everything but reading, editing its own isolated task, checking it and
  recording (`Broker.steward_run_refusal`). Those chats stay listed for good in `steward-run-chats.txt` beside the event log;
  while that list cannot be read, no app chat may release and no run starts. It cannot suspend a task, finish, release, install, cancel, take over, change maintenance or write
  live files: a reviewer outside the agent finishes and installs the fix.

### What it does, by who owns the blocker

**Blockers no session owns: the steward acts itself.** These have no approval card; they are
what the steward resolves with its own tools, then it fixes the cause or opens a task for an
agent to fix it.

| Blocker | Action |
| --- | --- |
| Maintenance left drained with no install running (`drain_left`) | `build_work` `maintenance` `resume`, in a chat an administrator opened; a started run records that it is needed |
| A check dropped by a broker restart (`check_dropped`) | `steward_action` `resubmit_check`: queues a fresh copy of the check (new job id, `resubmitted_from` naming the old one) only while the task's draft still has the check's inputs and nothing else is pending for it, then posts a board note to the task's owner. A changed draft is refused; the steward uses `note_owner` so the owner runs the check again |
| A stopped cleanup timer (`timer_missed`) | Host Admin `unit_restart` for the timer's unit, requested by an administrator; a started run records that it is needed |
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

**Fixing the cause.** The first message of a started run says that nobody reads its chat: it does the work and records it, and never
ends with a question. For a repeating rule the steward opens one broker task per cause, with
the cause, the incident and its event evidence, the test that must fail without the fix and
the doc to update. A started run writes that fix and checks it; a reviewer outside the agent finishes it. The steward ties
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
