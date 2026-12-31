# gl_access

| action | needs | notes |
| --- | --- | --- |
| connect | optional origin | Verifies the token and reports account, scopes, expiry and grants. Self-hosted GitLab needs its https origin. |
| list | — | The caller's GitLab grants with `grant_id`, reach, access and flags. No tokens. |

Call `connect` first in every GitLab task. A missing token returns `credential_missing` with the name, origin and token page to use; have the user save one through a credential tool if one is available (never in the chat), then retry `connect` once.