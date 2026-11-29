# cf_connect

Verifies the saved Cloudflare API token with `GET /user/tokens/verify`, lists the accounts
the token reaches and caches the account IDs and names in this user's own state, keyed by
the credential revision. Use it first in every Cloudflare task.

- `credential` defaults to `cloudflare`; pass a second name such as `cloudflare-work` when
  the user has more than one.
- With one account the result repeats its `account_id`; with several, pass `account_id` or
  an account name to the account tools.
- Error `credential_missing` or `credential_rejected` carries `next: "request_credential"`:
  ask the user to save a scoped API token (never a Global API Key), then retry once.
- A token that verified but reaches no account cannot be used; ask the user to check the
  token's account permissions.
