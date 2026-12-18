# prebuild_audit_task_view

Read-only view of the task you are auditing: its latest checks and jobs, current draft
diff and recorded evidence. The app fills in your own session; you pass at most `path`.

The brief's diff gives each changed file an even share; a file cut short ends with a
`... trimmed:` line. That file is not missing: call this tool with `path` set to it,
exactly as the brief lists it, and read its whole diff before judging it.
