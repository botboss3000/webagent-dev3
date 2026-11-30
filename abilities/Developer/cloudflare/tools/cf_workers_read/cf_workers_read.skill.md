# cf_workers_read

| action | needs | notes |
| --- | --- | --- |
| list | – | Scripts, workers.dev base URL and custom domains. |
| get | name | Bindings, compatibility date and flags, observability, cron triggers. |
| versions | name | Versions and deployments with rollout percentages. |
| routes | zone | `zone` is a zone ID; optional `script` filter. |
| domains | – | Optional `script` filter. |
| cron | name | Cron triggers. |
| secrets | name | Secret names only. |
