# cf_pages_deploy

Uploads a sandbox folder as a new deployment of a direct-upload Pages project and waits for
the result.

- `folder` is relative to this conversation's sandbox (for example `sites/my-site`).
- `branch` defaults to the project's production branch. **Another branch makes a preview
  deployment**: deploy there first, show the user the preview URL, and promote with a second
  call only after they agree.
- `.cf-manifest.json` in the folder records the last deployment from that folder. The result
  reports added, changed and removed files against it. If production moved since it was
  written, the call refuses with `stale_base`: another deployment changed the site. Do not
  pass `force` without the user accepting that their newer production deployment is
  overwritten.
- `message` is the deployment comment (default "Deploy from WebAgent").
- A Git-connected project is refused with `git_project`; a direct upload would be replaced
  by its next build.
- Dotfiles, `node_modules`, files over 25 MB and more than 20,000 files are skipped or
  refused. `_headers`, `_redirects`, `_routes.json` and `_worker.js` are sent as deployment
  settings, not as assets.
- Uploads are deduplicated by content key, so a repeat deploy of the same files is cheap.

The result includes `deployment_id`, `url`, `environment`, `previous_production`, file counts
and the diff. If it fails after the deployment was created, check `cf_pages_deployments`
before retrying: the deployment may exist. Never repeat an uncertain deploy blindly.
