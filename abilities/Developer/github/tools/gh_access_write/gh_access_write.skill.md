# gh_access_write

| action | needs | notes |
| --- | --- | --- |
| request | scope_kind, access, reason | Plus `repos` for `repos`, or `repo` and `branches` for `branch`. |
| revoke | grant_id | The id from `gh_access` action `list`. |

`request` opens the access panel in the conversation. The user chooses the final reach,
extra permissions, agents and expiry, and presses Grant; you cannot widen or press it
yourself. When the result says the panel is open, tell the user what you asked for and end
your turn; you are told their answer and continue by yourself. Then call `gh_access` action `list` once — a refusal is
`declined`, which means ask what to change rather than retrying the same request.

`revoke` only proposes removal; the user confirms in the same panel.
