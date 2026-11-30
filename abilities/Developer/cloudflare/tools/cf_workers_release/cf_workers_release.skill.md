# cf_workers_release

| action | needs | notes |
| --- | --- | --- |
| deploy | name, folder | worker.json plus modules; `rollout_percent` 100 replaces, less is gradual. |
| rollback | name, version_id | `percentage` defaults to 100. |

Declared secrets still need `cf_workers_write` action `secret_set`. A deploy does not change
routes. Critical: asks the user and is recorded.
