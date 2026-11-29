# cf_workers_pull

Downloads the script's text modules into `folder` and writes a `worker.json` with `main`,
`compatibility_date`, `compatibility_flags` and the non-secret bindings. Re-deploy with
`cf_workers_deploy` after editing.

Binary module parts (for example WASM) are listed under `skipped` and not written; this
version of the pull handles text modules only. Report that instead of pretending the folder
is complete.
