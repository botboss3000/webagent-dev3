# broker_incidents

## Usage

- Read the incidents the broker steward has opened (a stalled job, a long claim wait, an approval or user input left waiting, repeated failures) and a summary.
- Administrators only. Reads are unscoped: they cover every session and task.
- Incidents and the events behind them are kept 30 days.

`state` is open (default), closed or all; narrow with `rule` (one detector rule) or `task_id` (one task's Broker ID); page with `limit` (1-100) and `offset`. Each incident has `id`, `key`, `rule`, `task`, `timer`, `state`, times, `repeats`, `time_lost_seconds`, `summary`, `waiting_on_user` and `detail`, plus `fix_task`, `fix_task_state` and `fix_commit` once `steward_action` `link_fix` named a fix task. `summary` totals open incidents, the longest wait, active runs, incidents waiting on a user and repeats by rule. Closed and all pages add `history`: per rule, its incidents, repeats, time lost and how many have a fix task, most time lost first; read it before opening a fix task. Read the events behind one incident with `broker_events`.
