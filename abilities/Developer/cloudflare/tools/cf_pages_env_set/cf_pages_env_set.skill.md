# cf_pages_env_set

Sets one **plain** environment variable for one environment. Values are stored as
`plain_text`; they are visible to anyone who can read project settings, so a secret value
belongs in `cf_secret_set`. The change applies to deployments created after it, not to
deployments already live.
