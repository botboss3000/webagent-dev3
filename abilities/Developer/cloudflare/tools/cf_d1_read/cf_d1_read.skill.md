# cf_d1_read

| action | needs | notes |
| --- | --- | --- |
| databases | – | ID, name, creation time, table count. |
| query | database_id, sql | One read-only statement; `params` bind `?`. Capped at 1,000 rows. |

Only SELECT, WITH ... SELECT, a read PRAGMA or EXPLAIN runs here. A write is refused; use
`cf_d1_write` action `execute`.
