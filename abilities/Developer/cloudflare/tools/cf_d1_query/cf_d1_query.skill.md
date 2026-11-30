# cf_d1_query

Runs one **read-only** statement: SELECT, WITH ... SELECT, a read PRAGMA, or EXPLAIN. Writes
are refused; use `cf_d1_execute`, which asks the user. `params` bind `?` placeholders and may
be strings, numbers, booleans or null. Results are capped at 1,000 rows (`truncated: true`).
