# gl_repos_read

| action | needs | notes |
| --- | --- | --- |
| list | — | Only projects a grant covers. |
| get | repo | Default branch, visibility, description. |
| tree | repo | Optional `ref`, `path`, `limit` up to 1000. |
| file | repo, path | Optional `ref`, `max_bytes` up to 1 MB. |
| search | repo, query | Project-scoped blob search. |
| branches | repo | Optional `pattern`, `limit`. |

Refuse with `not_authorized` means the grant does not cover the project; follow its suggested scope with `gl_access_write` action `request`.