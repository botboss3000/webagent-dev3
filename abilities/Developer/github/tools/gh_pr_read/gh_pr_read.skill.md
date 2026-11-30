# gh_pr_read

| action | needs | notes |
| --- | --- | --- |
| list | repo | Optional state, head, base and limit (1–100). `merged` lists closed pulls that were merged. |
| get | repo, number | Adds additions, deletions, changed files, mergeable and body. |

Pull requests are read-only here; `gh_pr_write` comments and reviews, `gh_pr_create` opens, `gh_pr_merge` merges.