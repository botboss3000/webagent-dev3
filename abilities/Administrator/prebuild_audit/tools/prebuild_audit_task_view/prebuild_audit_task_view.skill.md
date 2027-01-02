# prebuild_audit_task_view

Read-only view of the task you are auditing: its latest checks and jobs, current draft
diff and recorded evidence. The app fills in your own session; you pass at most `path`.

The brief's diff gives each changed file an even share; a file cut short ends with a
`... trimmed:` line. That file is not missing: call this tool with `path` set to it,
exactly as the brief lists it, and read its whole diff before judging it; a long
diff ends with the `offset` to read on from.

A diff shows only the changed lines. Call it with `file` to read the finished file, changed or
not, as the release will have it; long files come in parts (`next_line` → `from_line`). The
checkout your other read tools open still holds the released version, so use it to search for
callers and to compare, never to judge the new code.

After the chat is compacted only what you wrote down about a view is left: call it again when you
need the text.
