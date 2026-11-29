# cf_pages_delete_deployment

Deletes one deployment that is not the current production deployment. `confirm_name` must
equal the deployment ID, so a mistyped ID cannot delete something else. Roll back instead of
deleting the current production deployment.
