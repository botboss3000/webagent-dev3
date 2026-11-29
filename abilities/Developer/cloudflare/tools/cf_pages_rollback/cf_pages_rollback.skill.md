# cf_pages_rollback

Makes `deployment_id` the current production deployment again. Get the ID from
`cf_pages_deployments` or `cf_pages_get`; a preview deployment can be rolled back to
production this way. The result names the previous production deployment so the change can
be reversed.
