# Issue Reporting

One shared tracker at `<state root>/db/issues.db`; every session writes and reads the same one.

## When to submit

- When a task section closes: what cost you a retry, workaround, guess or wrong answer.
- As soon as you notice it, while the error text and steps are fresh.
- When the user asks you to report it.
- When the turn-end reminder asks about a tool error or retry, file its cause (what should change), not the error text, which is filed automatically. Check existing entries first; if the cause is already filed, add an occurrence instead of a duplicate.

Do not file what you can still correct in this call, and do not report the same thing twice.

## Writing: `issue_write`

`submit` needs `kind`, `feature`, `title`, and that kind's fields: `bug` → `symptom` +
`evidence` (error text, steps, expected result); `improvement` → `proposed_change` +
`benefit`; `friction` → `awkward` + `cost`.

- A new `feature` name returns `similar_features`; when one is the same area, submit again
  with that exact name.
- `error_signature` is the exact error text. An exact signature match on a live row is
  always the same failure, whatever the title: the tracker appends an occurrence there
  (`created: false`) instead of filing a second row. Pass `confirm_new: true` only when
  they really differ; the separate row then keeps a suggested link to the one it matched.
- Similar wording does not block a filing: the new row is filed with `related` links —
  `suggested` to rows still being worked, `regards` to closed ones (a report that
  resembles a fix is told which one, and the fixed row is never reopened).
- `occurrence` (`entry`, `note`, optional `error_signature`) records it happening again.
- `comment` (`entry`, `body`) appends; comments are never edited.

Write what you actually saw, in words a later reader would search for.
Never include customer or user conversation content or personal data (names, contact
details, account or order details) in an issue: the tracker is shared across accounts.

Administrators: `issue_read` and `issue_manage` carry their own tool skills with the
audit workflow (relations, verification, resolving); load them with `load_skill` by tool
name.
