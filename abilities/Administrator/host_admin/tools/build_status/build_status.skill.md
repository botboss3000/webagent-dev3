# build_status

Read broker work; never changes anything. Calls run as the internal `build_work` tool.

Use `lessons` to look up fitting build hints before or during work: pass `paths`, `error` or
`tests` (optional `moment`), and no `task_id`. Replies also push hints by themselves.

| Action | Takes |
| --- | --- |
| `lessons` | optional `paths`, `error`, `tests`, `moment` (`edit` or `failure`): fitting hints |
| `status` | optional `job_id` (+ `detail` tests/artifacts/preparation/phases/log/record, `offset`; for a log use `detail=log` with `focus`, or `offset` -1 for its last page), or `task_id` (label or 64-hex id) or `target_task_id` to read another task |
| `notes` | optional `target_task_id`, `archived` |
| `receipt` | `request_id` of an earlier call |
| `preflight` | none (`offset` pages a long result); reports `checkout_drift` |
| `dependency_cache_status` | none |
| `production_status` | `release_id` |
| `production_list` | none |
| `maintenance`, `takeover_preview` | administrators only; `maintenance` with `mode: status` |

- Results are bounded to 16 KB, summary first. A larger result keeps `summary`, `status`,
  `state` and the small fields and lists the rest in `omitted_fields` with their sizes:
  read one with `detail` and `offset` (`record` pages the whole job). The user sees the full
  report on the Builds page; do not print it in chat.
- A queued job carries a `queue` block and a one-line `progress_note`. Do not poll: a
  background notice wakes you when a job ends or stalls.
- `status` for another session's task returns it under `other` (read-only).
