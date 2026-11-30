# cf_pages_write

| action | needs | notes |
| --- | --- | --- |
| create | name | Direct-upload project; `production_branch` defaults to `main`. Nothing is deployed. |
| domain_add | project, domain | Live after DNS and the certificate. |
| env_set | project, env_name, value | Plain text only; secret values use `secret_set`. |
| env_unset | project, env_name | Applies to the next deployment. |
| secret_set | project, secret_name, vault_key | The value stays in the vault. |

Changes apply to the next deployment, not to one already live.
