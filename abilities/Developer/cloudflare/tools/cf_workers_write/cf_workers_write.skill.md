# cf_workers_write

| action | needs | notes |
| --- | --- | --- |
| create | name | From `folder` (default `workers/<name>`) or a `template`; starter files are written first. |
| subdomain | name, enabled | Public workers.dev URL on or off. |
| route_add | zone, pattern, script | `zone` is a zone ID; `pattern` such as `example.com/*`. |
| domain_add | zone_id, hostname, script | Custom hostname in that zone. |
| cron_set | name, crons | Up to eight triggers, UTC. |
| secret_set | name, secret_name, vault_key | The value stays in the vault. |

A deploy never changes routing; add a route or the subdomain separately.
