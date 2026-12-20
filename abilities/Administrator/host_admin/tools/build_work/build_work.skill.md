# build_work

Internal broker tool: use build_edit (begin and manage tasks), build_release (check, finish, reopen, abandon, jobs) and build_status (status, notes, receipts) instead; their calls run as build_work. Only administrator maintenance drain and resume still need build_work itself; the full broker workflow is in `build-service/README.md`.
