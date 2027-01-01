# gh_access

| action | needs | notes |
| --- | --- | --- |
| connect | — | Verifies the token and reports account, token kind, scopes, expiry and grants. |
| list | — | The caller's grants with `grant_id`, reach, access and flags. No tokens. |

Call `connect` first in every GitHub task. With no usable token saved, `connect` opens the
credential box in this chat itself, with a link to GitHub's fine-grained token page that has
Contents and Pull requests ticked; the user picks the repositories, saves the token in the box
(never in the chat), then you retry `connect` once. Other GitHub tools still return
`credential_missing`: call `connect` then. `expires_soon: true` means the token expires within
seven days: say so, but keep working until GitHub rejects it.
