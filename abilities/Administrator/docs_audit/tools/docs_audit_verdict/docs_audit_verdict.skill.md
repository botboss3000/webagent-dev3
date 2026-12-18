# docs_audit_verdict

Give one decision per covering docs page with all six fields: `doc`, `decision`
(`update` or `unchanged`), `reason` (at most 1500 characters), `necessary`, `plain` and
`follow_ups` (`[]` when none; at most 8, each `{title, detail}`). Keep `reason` short and
move pointer details into `follow_ups`.

The tool only checks the decision's shape and returns it: nothing stores it or files its
`follow_ups`, so the decision stays in this chat. File the follow-up issue yourself with
`issue_write` (Issue Reporting) when this agent has it; otherwise list the follow-ups in
your reply.
