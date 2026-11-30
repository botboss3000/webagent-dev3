# cf_kv_write

| action | needs | notes |
| --- | --- | --- |
| create_namespace | title | Add the returned ID to `worker.json` as a `kv_namespace` binding. |
| put | namespace_id, key, value | Text up to 256 KB; optional `expiration_ttl`. |

Binary and larger values are not supported inline.
