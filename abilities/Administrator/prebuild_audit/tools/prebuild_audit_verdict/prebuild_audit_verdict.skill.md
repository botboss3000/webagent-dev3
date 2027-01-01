# prebuild_audit_verdict

## Returning the verdict

Call `prebuild_audit_verdict` with:

- `criteria`: the frozen criteria exactly as the broker supplied them.
- `verdict`: `pass`, `revise`, `ask` or `stop`.
- `findings`: one or more findings. Each names one criterion id and has its own
  verdict (`met`, `partly`, `not met`, `unclear` or `out of scope`), `evidence`
  (what you saw), `required_change` (empty unless something must change),
  `user_input_needed` (true when only the user can settle the criterion) and `tests`
  (`coverage` and `missing_cases`).
  A finding with a `required_change` also names its `harm`: what goes wrong if the release
  goes out without it (`broken behaviour`, `security`, `data loss`, `failed build`), or `none`. With a harm it names
  its `confidence`: `proven` or `suspected`.
  A fault no request covers goes under the criterion `other`.
  A finding that is not met may add `cause` (unclear intent, missing guidance, missing
  or weak tool, model limitation, auditor false positive) and `area` (where it sits,
  such as docs or Builds page); the broker files one grouped audit-feedback Issue per
  cause and area and adds later ones as occurrences. Give both or neither: a pair that is incomplete or
  not as described here is left out, and the verdict is still recorded.
  `docs` marks a fault in a docs page (`false page`, `false security page` or `incomplete`); its required change starts
  with the page (`In docs/x.md, …`). `existing: true` marks a fault that was there before the change; it
  needs the verdict `partly`, `not met` or `unclear` and a required change. Neither ever holds
  the release. `known_issues` names entries of the issue tracker about the same fault or code, each with `entry`,
  `relation` and a short `note`; at most 3 different ones in a verdict.

## Asking the user

With verdict `ask`, give the finding that needs the user a `question` (at most 200
characters) and 2-3 `choices`. Write it for the user, not the builder: say what their
messages asked for and what is in doubt, for example "Your messages asked for X and Y.
The change also does Z. Did you want Z?" with "Yes, keep Z" and "No, remove Z". The
broker adds "Something else…" and shows your words unchanged.

## Rules the tool enforces

- Every finding must name a criterion in the frozen intent record.
- `pass` may not contain a `not met` criterion.
- `revise` needs at least one `not met`, `partly` or `unclear` finding with a required change.
- In a `revise`, an unmet finding with a required change needs `harm`.
- Every finding needs `tests`; `weak` or `missing` coverage needs `missing_cases`.

The tool returns the validated verdict, the criteria covered and the unmet
criteria. The broker records the verdict: `pass` allows deployment, `revise`
sends the release back, unless no required change has a proven harm (then it goes on and
the changes are its follow-ups), `ask` waits
for the user, and `stop` cancels the job before deployment. A `stop` gets no finding
numbers, so the builder cannot dispute it; a report-only audit only records it. The third
send-back of one release asks the user what to do, whatever the finding. After that question
your verdict can no longer be changed.
