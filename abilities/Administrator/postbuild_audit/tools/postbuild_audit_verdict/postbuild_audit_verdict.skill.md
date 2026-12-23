# postbuild_audit_verdict

## Returning the verdict

Call `postbuild_audit_verdict` with:

- `criteria`: the frozen criteria exactly as the broker supplied them.
- `verdict`: `pass`, `revise`, `ask` or `stop`. A pass goes to the user, not the
  builder: it is shown in their chat as the closing word on the change, so write its
  summary as a short completion message for them. Revise, ask and stop go to the builder.
- `findings`: one or more findings. Each names one criterion id and has its own
  verdict (`met`, `partly`, `not met`, `unclear` or `out of scope`), `evidence`
  (what you saw), `required_change` (empty unless something must change),
  `user_input_needed` (true when only the user can settle the criterion) and `tests`
  (`coverage` and `missing_cases`).
  A finding that is not met may add `cause` (unclear intent, missing guidance, missing
  or weak tool, model limitation, auditor false positive) and `area` (where it sits,
  such as docs or Builds page); the broker files one grouped audit-feedback Issue per
  cause and area and adds later ones as occurrences.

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
- Every finding needs `tests`; `weak` or `missing` coverage needs `missing_cases`.

The tool returns the validated verdict, the criteria covered and the unmet
criteria. The broker records the verdict; you never write to its store.
Each criterion gets at most three fix rounds; the broker opens the audit card
after that.
