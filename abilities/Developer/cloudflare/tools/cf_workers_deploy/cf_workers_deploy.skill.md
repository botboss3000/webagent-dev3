# cf_workers_deploy

Uploads the folder as a new script version. `rollout_percent` 100 (default) replaces the
whole deployment; 1–99 uploads a version and sends that share of traffic to it. The result
names the previous version so `cf_workers_rollback` can restore it, and lists declared
secrets that still need `cf_secret_set`.

Modules are the folder's files except `worker.json`; `main` must be one of them. Dotfiles
are skipped, nested module paths are refused, and each module is limited to 10 MB.

A route or workers.dev URL only reaches the new version after `cf_workers_route_add` (or an
existing route) points at the script; a deploy does not change routing.
