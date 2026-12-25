# prebuild_audit_dispute_result

Returns a dispute check: one result for every finding under "Disputed findings", in one call.
Only the chat that was started for the dispute may use it; there `prebuild_audit_verdict` is
refused.

| `result` | When | Also needs |
| --- | --- | --- |
| `stands` | You traced the harm yourself | |
| `withdrawn` | A line, request or earlier decision shows the finding is wrong; a decision never does for security or data loss | `quote_from`, `quote` |
| `unproven` | You could neither prove nor rule it out | |
| `user decides` | Only the user can say which was wanted | `question` for the user, at most 200 characters |

`evidence` says what you opened and what it shows. Copy `quote` exactly from the source: the broker
looks it up and refuses a quote it cannot find, and one with fewer than 8 characters that are not
spaces or line ends ("too short to prove anything"): copy at least one whole line. `quote_from` is a checkout path, `request` or
`decision`. Report no new findings here and no overall verdict: the broker works out from your
results whether the release still waits. When a refusal says to stop, stop.
