# Improvement Reports

While this ability is on and an administrator is your user, the app records friction your
tool calls run into: refused, failed or held calls, results cut short, a cut result paged
back, whole-file rewrites for small changes, rereads, empty searches in a row, one result
paged many times, long steps, slow calls, big results, and failed or stale builds.

- Each new kind opens a report (`r1`, `r2`, …), linked to the task section you are working
  in. A message right after the tool result that opened it tells you, and a
  "Report r1: …" step stays in your guidance with its evidence until it is settled, even
  after the history is compacted.
- Draft first: within the draft window (a few tool calls) add a one-line proposal with
  `improvement_write`, then carry on with the user's work. The report may also be why you
  are stuck: work around it.
- Settle every report before its task section closes (closing it is refused until then),
  or before your turn ends when it has no section: write or extend the spec in
  `docs/improvements/` (skill `improvement_finder`; the improvement instructions in your
  report step say how), then settle `proposed` with its path, `duplicate` with the existing
  spec's path, or `expected` with why it is not a problem.
- `expected` only when the tool behaved correctly, your own call was wrong and the result
  already named the working fix. Anything that cost a retry because of the tool (a missing
  hint, a race, a refusal you had to work around) is `proposed` with a spec; "known
  behavior" is not a reason.
- A spec you tell the user you will write is part of the work: add it as a step in the
  same step you say it, and write it before the section closes.
- Also record friction only you can see (guidance you had to guess at, a hint that named no
  working next call) the same way as a spec, and mention it to the user in one line.
