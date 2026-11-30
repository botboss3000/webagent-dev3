# cf_pages_read

| action | needs | notes |
| --- | --- | --- |
| projects | – | Name, subdomain, domains, branch, latest deployment, source type. |
| project | project | Adds the ten latest deployments. |
| deployments | project | `deploy_env` filters production or preview; `per_page` at most 50. |
| domains | project | Custom domains with validation status. |
| env | project | Plain variables and secret names for `environment` (production by default). |

A `source` of `github` or `gitlab` means Cloudflare builds it from the repository; direct
upload would be overwritten.
