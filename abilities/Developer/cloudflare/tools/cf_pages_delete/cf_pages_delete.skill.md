# cf_pages_delete

| action | needs | notes |
| --- | --- | --- |
| project | project, confirm_name | Deletes every deployment. |
| domain | project, domain, confirm_name | The site stays on its pages.dev address. |
| deployment | project, deployment_id, confirm_name | A non-current deployment only. |

Critical and recorded. Offer rollback or domain removal before deleting a project when the
user only wants to undo a deploy.
