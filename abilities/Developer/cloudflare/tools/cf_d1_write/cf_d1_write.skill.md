# cf_d1_write

| action | needs | notes |
| --- | --- | --- |
| create | name | The database starts empty; create tables with `execute`. |
| execute | database_id, sql | One statement that changes the data; asks the user. |

Read the current rows with `cf_d1_read` action `query` and state what will change. After an
unclear result, query the rows before retrying.
