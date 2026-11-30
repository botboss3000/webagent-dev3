# cf_workers_delete

| action | needs | notes |
| --- | --- | --- |
| worker | name, confirm_name | Deletes the script everywhere. |
| route | zone, route_id, confirm_name | The Worker keeps running on other routes. |
| domain | domain_id, confirm_name | Removes a custom hostname. |
| secret | name, secret_name, confirm_name | The next deploy fails until it is set again. |

Critical and recorded. Read routes first and offer removing them when the user only wants to
stop traffic.
