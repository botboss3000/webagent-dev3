# build_work

Internal broker tool: use build_edit (begin and manage tasks), build_release (check, finish, reopen, abandon, jobs) and build_status (status, notes, receipts) instead; their calls run as build_work. Only administrator maintenance drain and resume, and the queue order actions below, still need build_work itself; the full broker workflow is in `build-service/README.md`.

Queue order, only when the user asks for it: `queue_move` moves a queued job to the front, the back, or just before or after another queued job; `queue_bump` stops a running release before any deployment effect and puts it back in the queue at such a place, losing its partial work. Your own jobs move back freely; going ahead of another session's jobs, or moving or bumping another session's job, needs an administrator and a `reason`, which each session passed receives as a board note. A live broker install's release always stays first.

An uncertain release that holds the queue is checked by the broker once a minute: it records on the job receipt what is served (this build, the one before it, or neither) and posts its finding and the exact clearing call on the release's task board, and it alerts the holding task and waiting tasks after a few minutes. Read that note before `reconcile`; the broker may already have settled a proven case itself.
