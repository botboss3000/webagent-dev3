# cf_workers_cron

Reads the script's cron triggers (`crons`). A Worker only runs a scheduled handler if its
code exports `scheduled`.
