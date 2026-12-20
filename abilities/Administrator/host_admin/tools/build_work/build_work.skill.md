# build_work

Internal broker tool: use build_edit (begin and manage tasks), build_release (check, finish, reopen, abandon, jobs) and build_status (status, notes, receipts) instead; their calls run as build_work. Only administrator maintenance drain and resume still need build_work itself; the full broker workflow is in `build-service/README.md`.

An uncertain release that holds the queue is checked by the broker once a minute: it records on the job receipt what is served (this build, the one before it, or neither) and posts its finding and the exact clearing call on the release's task board, and it alerts the holding task and waiting tasks after a few minutes. Read that note before `reconcile`; the broker may already have settled a proven case itself.
