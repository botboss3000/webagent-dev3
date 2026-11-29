# cf_pages_get

`project` is the Pages project name (lowercase letters, digits and hyphens). Returns the
project as `cf_pages_list` shows it plus its ten latest deployments, each with ID, short ID,
URL, environment (`production` or `preview`), branch, creation time and stage status.

A Git-connected project's deployments come from its repository builds; its URL is the
source of truth for what is live.
