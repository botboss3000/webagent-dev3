# Issue Reporting

One shared tracker at `<state root>/db/issues.db`; every session writes and reads the same one.

## When to submit

- When a task section closes: what cost you a retry, workaround, guess or wrong answer.
- As soon as you notice it, while the error text and steps are fresh.
- When the user asks you to report it.

Do not file what you can still correct in this call, and do not report the same thing twice.

## Writing: `issue_write`

`submit` needs `kind`, `feature`, `title`, and that kind's fields: `bug` → `symptom` +
`evidence` (error text, steps, expected result); `improvement` → `proposed_change` +
`benefit`; `friction` → `awkward` + `cost`.

- A new `feature` name returns `similar_features`; when one is the same area, submit again
  with that exact name.
- `error_signature` is the exact error text: the same signature in the same feature is
  always a duplicate, whatever the title says.
- `submit` returns `matches` with `created: false`; then `add_to: <entry>` to record another
  occurrence, or `confirm_new: true` only when they really differ.
- `occurrence` (`entry`, `note`, optional `error_signature`) records it happening again.
- `comment` (`entry`, `body`) appends; comments are never edited.

## Reading and managing (administrators)

- `issue_read` `search` filters by `query`, `feature`, `kind`, `status`, `limit`; `get`
  returns one entry with its occurrences and comments. Search before resolving: one report
  usually has related entries that must be resolved together.
- `claim`: `entries` plus the `broker_id` doing the work; stores who and which task.
- `resolve`: `entries` (one or many), `status` `resolved` or `wontfix`, the `commit` that
  delivered the fix and a `note`; both are stored on every entry changed.
- `merge` (`entry` into `into`, same feature) keeps `merged_into`; `set_priority`,
  `feature_rename`, `feature_merge` curate.
- `revise` (`entry` plus any of `title`, `body`, `detail`, `error_signature`) rewords an open
  entry; the replaced text is kept as a comment, so a correction never erases history.

Write what you actually saw, in words a later reader would search for. Do not resolve an
entry you have not verified.
