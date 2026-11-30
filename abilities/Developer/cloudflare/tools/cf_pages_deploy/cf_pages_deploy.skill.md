# cf_pages_deploy

| action | needs | notes |
| --- | --- | --- |
| deploy | project, folder | `branch` defaults to production; another branch is a preview. `message` is the deploy note. |
| rollback | project, deployment_id | The result names the previous production deployment. |

`.cf-manifest.json` in the folder records the last deploy. If production moved since, the
deploy refuses with `stale_base`; use `force` only after the user accepts overwriting it. A
Git-connected project is refused with `git_project`.

Critical: asks the user, is recorded, and cannot be saved as always-allow. After an unclear
result, check `cf_pages_read` action `deployments` before retrying.
