# gh_pull

Copy the repository at a ref into `repos/github/<owner>/<name>@<ref>` (or `path`), write
`.webagent-repo.json` as the base manifest, and edit with the sandbox tools.

- Text files up to 512 KB are pulled; binary or larger files are listed as skipped and are
  never deleted or changed by `gh_commit`.
- The result names the folder and base commit. Pull before every edit round.
- A folder with files is refused unless `overwrite` is true; ask the user first.