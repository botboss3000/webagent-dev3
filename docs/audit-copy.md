---
title: "Protected copy of account events"
status: living
summary: "The host's protected copy of account events, its status file, and when administrators are warned about it"
covers: crates/modules/administration/src/audit_copy.rs
---

# The protected copy of account events

A program of the host's root user (`v3-audit-copy`, every 15 minutes) copies account events and administrator alerts into monthly files that the app cannot change or
remove. It is installed on the host by an administrator, not by a release, and an installation can be without it.

## The status file
After each run the program replaces `audit-copy.json` in the runtime folder's `host` folder. That folder belongs to root; the app can only read it. The file holds times and fixed
words, never anything from an event:

| Field | Meaning |
| --- | --- |
| `version` | 1 |
| `ran_at` | the newest run that came to its end |
| `last_good` | the newest run without a problem, or null |
| `last_problem` | the newest run with one: `at` and `problems`, also when later runs were good. Null if there was none |

The words: `app_db_unreadable`, `accounts_file_unreadable`, `accounts_file_not_named`, `older_database`, `took_too_long`. A run that was ended from outside writes nothing, so the times get old.

## The warning
The API's watch (`check_audit_copy` in `crates/modules/administration/host/api/supply_chain.rs`) reads the file every 5 minutes, also while the build broker sleeps. The rules are in
`crates/modules/administration/src/audit_copy.rs`. The alerts are on the administrator Notifications page and follow `config/notifications/admin-alerts.json`:

- `audit_copy_failed`: a run had a problem. Told once, also if the next run was good; while it lasts or comes and goes, once a day. After an hour without it, it is over.
- `audit_copy_stale`: no good run for an hour, or a status that was there is gone, unreadable or not in the form above. Told when the watch has found this for 20 minutes, because after
  the host was off or asleep the program needs its next run first; then once a day until a run is good.

Each also files an issue ([system failures](issue-reporting/system-failures.md)), whatever the alert settings. Without a status file from the start there is no warning.

Whoever controls the app's user can hide these warnings, but cannot change the status or the copy. For a check that does not depend on the app, an administrator of the host
reads the program's own `status.json` in its state folder and the result of its service.
