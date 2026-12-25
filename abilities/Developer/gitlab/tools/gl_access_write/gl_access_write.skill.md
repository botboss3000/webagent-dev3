# gl_access_write

| action | needs | notes |
| --- | --- | --- |
| request | scope_kind, access, reason | Plus `repos`, or `repo` and `branches`. |
| revoke | grant_id | From `gl_access` action `list`. |

The panel decides the final reach, extra permissions, agents and expiry. End your turn: you are told their answer and continue by yourself. Then call `gl_access` action `list`; a declined request means ask what to change.