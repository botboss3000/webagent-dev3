# cf_storage_delete

| action | needs | notes |
| --- | --- | --- |
| kv_namespace | namespace_id, confirm_name | Deletes every key; `confirm_name` is the title. |
| kv_key | namespace_id, key, confirm_name | Read the value first if it may be needed. |
| d1_database | database_id, confirm_name | Data cannot be recovered. |
| queue | queue_id, confirm_name | Undelivered messages are lost. |
| r2_bucket | name, confirm_name | The bucket must be empty. |

Critical and recorded.
