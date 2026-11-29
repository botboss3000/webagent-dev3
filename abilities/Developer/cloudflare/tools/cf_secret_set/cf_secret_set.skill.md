# cf_secret_set

Writes a secret from the vault to a Worker or a Pages project. The value never passes
through the model: the user saves it first with `request_credential` (a name such as
`cf-secret-api-key`, stored for `https://api.cloudflare.com`), and `vault_key` names that
entry.

- Worker: sets the script secret (the binding is available as `env.<SECRET_NAME>`).
- Pages: sets a `secret_text` environment variable on the production environment.

Never put a secret in a file, a `plain_text` binding, `cf_pages_env_set`, or chat. After
setting it, redeploy if the code did not already declare the binding.
