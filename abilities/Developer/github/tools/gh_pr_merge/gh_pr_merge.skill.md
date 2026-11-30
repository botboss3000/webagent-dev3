# gh_pr_merge

Merge `number` with `method` (merge, squash or rebase). The grant must allow merging and
cover the pull request's base branch. `delete_branch` also needs the delete-branch
permission; it is checked before the merge. A refused merge says why; never retry an
uncertain merge before reading the pull request.