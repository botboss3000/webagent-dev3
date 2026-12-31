# gh_access

| action | needs | notes |
| --- | --- | --- |
| connect | — | Verifies the token and reports account, token kind, scopes, expiry and grants. |
| list | — | The caller's grants with `grant_id`, reach, access and flags. No tokens. |

Call `connect` first in every GitHub task. A missing token returns
`credential_missing` with the name, origin and token page to use; have the user save one
through a credential tool if one is available (never in the chat), then retry `connect` once. `expires_soon: true` means the token expires within
seven days: say so, but keep working until GitHub rejects it.
