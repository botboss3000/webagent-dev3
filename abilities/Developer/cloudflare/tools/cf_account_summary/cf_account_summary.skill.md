# cf_account_summary

Returns one count per service in the chosen account: Pages projects, Workers scripts,
zones, KV namespaces, R2 buckets and D1 databases. A section that could not be read says
why (usually a missing permission on the token) instead of reporting zero; report that
limitation rather than assuming the account is empty.

Pass `account_id` (or an account name) when the token reaches several accounts.
