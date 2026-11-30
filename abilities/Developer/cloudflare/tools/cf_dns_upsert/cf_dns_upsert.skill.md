# cf_dns_upsert

Creates or updates one record matched by type and name. `ttl` 1 means automatic; `proxied`
applies to A, AAAA and CNAME only. `name` may be a label (`www`), `@`, a wildcard, or a full
name. The result gives `before` (null on create) and the new `record`.

Proxied records are public-facing: say so before turning the orange cloud on. This is a
critical action; it asks the user and is recorded.
