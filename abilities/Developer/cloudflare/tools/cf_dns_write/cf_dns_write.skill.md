# cf_dns_write

| action | needs | notes |
| --- | --- | --- |
| upsert | zone, type, name, content | Creates or updates one record; returns before/after. `ttl` 1 is automatic. |
| delete | zone, record_id, confirm_name | `confirm_name` must equal the full record name. |

`name` may be a label, `@`, a wildcard or a full name. `proxied` applies to A, AAAA and
CNAME and makes the record public; say so. Critical: asks the user and is recorded.
