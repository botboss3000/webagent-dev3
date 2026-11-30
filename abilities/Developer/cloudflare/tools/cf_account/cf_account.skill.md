# cf_account

| action | needs | notes |
| --- | --- | --- |
| connect | – | Verifies the token and lists the accounts it reaches. Start here. |
| summary | – | Counts Pages, Workers, zones, KV, R2 and D1; a section error usually means a missing permission. |

An error with `next: "request_credential"` means save a scoped token first (name
`cloudflare`, origin `https://api.cloudflare.com`), then retry once. With several accounts,
pass `account_id` or an account name to the account tools; the error lists the choices.
