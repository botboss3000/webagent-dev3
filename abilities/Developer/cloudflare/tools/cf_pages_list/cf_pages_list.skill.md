# cf_pages_list

Lists up to 100 Pages projects with name, `subdomain`, custom `domains`, production branch,
creation time, `source` and latest deployment. `source` is `direct_upload` for a project
uploaded by an agent or wrangler, and `github` or `gitlab` for one built from a repository.

`truncated: true` means more projects exist than one page returns; report that and narrow
the request rather than assuming the list is complete.
