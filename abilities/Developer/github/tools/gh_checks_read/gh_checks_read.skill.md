# gh_checks_read

| action | needs | notes |
| --- | --- | --- |
| status | repo, optional ref | Check runs with status and conclusion. |
| jobs | repo, run_id | Workflow jobs with status and conclusion. |
| log | — | Unsupported: the log redirect points at another origin, which this ability never follows with the token. Use `jobs` instead. |

Checks are read-only. A repository with no checks returns an empty list; say so rather than retrying.