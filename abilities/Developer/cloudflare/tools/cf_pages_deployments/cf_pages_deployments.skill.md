# cf_pages_deployments

Lists deployments newest first: ID, short ID, URL, environment, branch, creation time and
stage status. `env` limits the list to `production` or `preview`; `page` starts at 1 and
`per_page` is 1 to 50 (default 10). `total_count` says how many exist, so use it to decide
whether another page is worth reading.
