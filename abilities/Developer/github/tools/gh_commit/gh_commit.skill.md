# gh_commit

Commit the sandbox folder `gh_pull` made. The app computes the change set from the pulled
base, scans added lines for credentials, and refuses a move that would overwrite someone
else's work.

- `path` is the pulled folder, `branch` the branch to update, `message` the commit message.
- The branch must be in the user's grant; a branch grant only covers its listed branches.
- Nothing changed returns `committed: false`. A moved branch with overlapping changes
  returns `stale_base`: pull again and redo the edit.
- A protected branch returns `branch_protected`: commit to a new branch and open a pull request.
- CI files (`.github/workflows/`, `.gitlab-ci.yml`) are flagged in the result.
- Never retry an uncertain commit before reading the branch.