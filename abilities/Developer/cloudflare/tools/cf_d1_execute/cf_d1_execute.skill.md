# cf_d1_execute

Runs one statement that changes the database (INSERT, UPDATE, DELETE, CREATE, PRAGMA writes
and so on). It asks the user first. Read the current rows with `cf_d1_query` and state what
will change before approving. A statement with an unclear outcome must be checked with
`cf_d1_query` before retrying.
