# cf_account

| action | needs | notes |
| --- | --- | --- |
| connect | – | Verifies the token and lists the accounts it reaches. Start here. |
| summary | – | Counts Pages, Workers, zones, KV, R2 and D1; a section error usually means a missing permission. |

With no usable token, `connect` itself opens a box in the chat for the user to save a scoped
token (`requested: true`; name `cloudflare`, origin `https://api.cloudflare.com`): tell the
user which permissions to grant, wait until it is saved, then call `connect` once more. With several accounts,
pass `account_id` or an account name to the account tools; the error lists the choices.
