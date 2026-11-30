# cf_queue_write

| action | needs | notes |
| --- | --- | --- |
| create | name | A consumer is configured on the queue separately. |
| send | queue_id, body | One text message, at most 100 KB; delivery is asynchronous. |
