# gl_access

| action | needs | notes |
| --- | --- | --- |
| connect | optional origin | Verifies the token and reports account, scopes, expiry and grants. Self-hosted GitLab needs its https origin. |
| list | — | The caller's GitLab grants with `grant_id`, reach, access and flags. No tokens. |

Call `connect` first in every GitLab task. A missing token returns `next: "request_credential"`; ask the user to save one with the exact arguments the result gives, then retry `connect` once.