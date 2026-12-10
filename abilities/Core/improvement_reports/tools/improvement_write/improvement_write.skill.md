# improvement_write

- Draft first: `{"report":"r1","draft":"Name the working next call in the refusal"}`
  within the draft window the report step names (one line, what the fix could be).
- Settle once handled: `{"report":"r1","settle":"proposed","note":"docs/improvements/<topic>.md"}`
  after you wrote or extended that spec; `"duplicate"` with an existing spec's path; or
  `"expected"` with why it is not a problem. Draft and settle may go in one call.
- Paths must be `.md` files under `docs/improvements/`. An unknown id is refused with the
  session's report list.
