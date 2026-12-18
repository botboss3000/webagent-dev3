# steward_action

## Usage

- For the Steward agent: act on one incident from `broker_incidents`. Administrators only.
- Every call is logged as a `steward_action` event carrying the incident id (kept 30 days, readable with `broker_events`).

`incident_id` is the incident's `id` number. `target_task_id` defaults to the incident's task.

- `{"incident_id":7,"action":"note_owner","reason":"…"}` posts `reason` as a board note on the task (or `target_task_id`), so its owner's session is woken.
- `{"incident_id":7,"action":"resubmit_check","reason":"…"}` queues a check a broker restart dropped again and notes its owner; only on an open `check_dropped` incident.
- `{"incident_id":7,"action":"kick_queue","reason":"…"}` runs the scheduler for a job queued while the broker was idle; only on an open `queued_idle` incident.
- `{"incident_id":7,"action":"link_fix","target_task_id":"<fix task Broker ID>","reason":"…"}` ties the incident to the broker task that fixes its cause; `broker_incidents` then shows that task's state and release commit.
- `{"incident_id":7,"action":"record","reason":"…"}` only records what you decided and why.

The steward observes and nudges; it never forces installs, cancels or abandons another session's task, changes models or touches production. When an incident needs any of those, record it and tell the user what an administrator should do.
