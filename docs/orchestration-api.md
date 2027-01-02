---
status: API reference
summary: Admin/orchestration API routes and auth
covers: src/api/user.rs, src/api/progress.rs, src/api/build_dashboard.rs, crates/modules/chat/host/api/sessions.rs, crates/modules/administration/host/api/performance.rs, crates/modules/accounts/src/authentication.rs
---

# V3 orchestration API

Status: implemented in the v3 development release. The run-log and
single-build-result routes passed authenticated checks at the v3 origin.
The current public development URL is `https://dev.webagent.live`. This API
does not expose SQLite files, encryption keys, provider transcripts, or the
protected build broker socket.

## Authentication and authority

The general `/api/v3` routes use the existing browser session. Sign in with
`POST /api/v3/auth/login` using an approved account and a JSON body containing
`username` and `password`; an optional `agent` signs in at an agent with accounts of
its own ([accounts-sign-in.md](accounts-sign-in.md)). Keep the returned `v3_session` cookie and
`csrf_token` private. Send the cookie on reads. Also send
`X-CSRF-Token: <csrf_token>` on writes. The cookie is Secure on the public
HTTPS origin; HTTP clients using the Tailscale origin must explicitly attach
it. Routes under `/api/v3/admin` additionally require live administrator
authority. Session routes check user ownership and the selected agent's live
access. A changed or revoked grant can make a later read fail.

The optional `/api/v3/admin/messaging` bearer API is separate. If an
administrator has already configured `V3_MESSAGE_API_TOKEN`, it supports only
session creation, message submission, and snapshot reads as the administrator.
The token does not authorize the general orchestration, run-log, approval, or
build-result routes. An unset token disables that API. No bearer credential is
needed to use the browser-session routes.

## Route map

| Method and path | Purpose | Authority |
| --- | --- | --- |
| `POST /api/v3/sessions` | Create a session; body includes `client_request_id`, optional `title` and `agent_id` | Signed-in user with agent access; CSRF |
| `POST /api/v3/sessions/{session_id}/messages` | Submit text with `client_message_id`; returns 202 and `run_id` | Session owner with agent access; CSRF |
| `GET /api/v3/sessions/{session_id}` | Public chat, recent runs and last sequence. `?since={seq}&history_revision={r}` returns only messages after `since` plus the newest 50; `?view=summary` returns only `{"session": …}`, the row a client needs to attach to the chat, with no history read; `?view=work` adds to that row the open `runs` (`id`, `status`) and waiting messages in `queue` (`id`, `status`, `revision`), what stopping a chat of any length needs; `?view=panels` adds to it only what waits for the person: `runs` that wait for an approval, unanswered `components`, the private panel in `app_view` and, in an outside agent's chat, `outside.held` (the page behind an outside agent's link reads it); `?view=news` returns that row, `others` (somebody else is or was in the chat), `working` (a run is going) and `news`, what a website's closed chat asks: `open` (others are in the chat, or a person is asked for), `help` (the standing request's id), `staff` (how many of the team are in it) and `wrote` (`{seq, staff}` of the newest unread People message), no name and no text. `components` holds at most 64 cards: the open ones, then the newest; a new card removes the oldest answered or dismissed ones beyond 64, never an open one. Every answer carries `run_cursor`; sending it back as `runs_after` with a valid `since` returns `runs_delta: true`, only the runs written since in `runs`, and `run_window` (the newest 100 run ids, newest first); otherwise `runs_delta` is false and `runs` is the newest 100. `tail=1` makes a read without a valid `since` return only the newest 50 messages, and adds `first_seq` (the chat's lowest sequence) to the answer. `?before={seq}&history_revision={r}&limit={1-50}` returns only `{messages, first_seq, history_revision}`: the newest `limit` messages below `before`, with the full read's per-caller projection; another history answers 409. `notices=<id,id,…>` (up to 50 `notice:<run id>` ids of run-notice cards the reader holds; other ids are ignored) adds `removed_notices` to a read other than `before`/`view=summary`: the ids this chat no longer has (a resumed run's or a cleared loop-stall notice), so the reader drops those cards; without the key the answer is unchanged. `line=1` (sent while the page shows a queued run) adds `line_place` when the caller's own run waits in the agent's people-at-once line: 1 is next, 21 means more than 20 (`docs/person-limits.md`) | Session owner with agent access |
| `GET /api/v3/sessions/{session_id}/tree` | `{"sessions": […]}`: the chat's sub-agent family as public session rows (its root and the root's active descendants of the same agent; at most 16 levels each way and 100 rows; an archived or module-silent session is not a row). A build auditor chat counts as a child of its builder chat (`audit_builder_session_id`), so it is a row only when it runs on the same agent. Empty for everybody else in the chat; the embedded widget's credential is refused (403) | Session owner with agent access |
| `GET /api/v3/sessions/{session_id}/audit-launches` | `{"launches": […]}`: the build audit chats of this builder chat, each with `role` (prebuild, dispute, postbuild or second), `session_id`, `status` and, once finished, `verdict`. Empty in a build without the administrator feature; the embedded widget's credential is refused (403) | Session owner |
| `GET /api/v3/sessions/{session_id}/events?after={seq}` | Session event stream | Session owner with agent access |
| `GET /api/v3/sessions/{session_id}/runs/{run_id}/progress` | Content-free status and checkpoint summary | Session owner with agent access |
| `GET /api/v3/sessions/{session_id}/runs/{run_id}/diagnostics` | Bounded checkpoint decisions and revisions | Session owner with agent access |
| `GET /api/v3/sessions/{session_id}/runs/{run_id}/logs?after={seq}` | One run's private interaction log, at most 100 events per page | Administrator who owns the session and retains agent access |
| `POST /api/v3/runs/{run_id}/{action}` | Existing run control such as cancellation or continuation | Session owner with agent access; CSRF |
| `POST /api/v3/approvals/{approval_id}/decision` | Existing approval decision | Session owner with agent access; CSRF |
| `GET /api/v3/sessions/{session_id}/tasks` / `POST` | Session-scoped task records (list/create) | Session owner with agent access |
| `GET /api/v3/sessions/{session_id}/actions` and `GET /api/v3/actions` | Action records for the session / installation | Session owner with agent access |
| `POST /api/v3/sessions/{session_id}/visit` | Record/refresh a session visit | Session owner with agent access |
| `GET /api/v3/sessions/{session_id}/messaging-routes` | Allowed native cross-session messaging routes | Session owner with agent access |
| `GET /api/v3/admin/builds` | Recent build dashboard and container status | Administrator |
| `GET /api/v3/admin/builds/{job_id}/result` | One durable build job, including bounded log and structured Rust test result | Administrator |
| `POST /api/v3/admin/builds/{job_id}/extend-park` | Add 5 minutes to a parked release's deadline, up to 60 minutes after parking (see `docs/build-audit.md` "Parked releases") | Administrator; CSRF |
| `POST /api/v3/admin/builds/{job_id}/audit-now` | Start an audit of a finished release, also while the auditors are off (see `docs/build-audit/late-audit.md` "Audit now") | Administrator; CSRF |
| `GET /api/v3/admin/builds/{job_id}/audits` | One build's audit switches and every audit of its release, with each auditor's last message and each fault's issue (see `docs/build-audit/per-build.md`) | Administrator |
| `POST /api/v3/admin/builds/{job_id}/audit-switch` | Body `{"stage": "pre" or "post", "on": true or false}`: turn the audit before or after this build's release on or off, for this build only; 409 with the broker's reason when it is too late | Administrator; CSRF |
| `POST /api/v3/admin/builds/{job_id}/audit-handover` | The brief with which an agent outside the app audits a finished release: `{audit_id, brief}` | Administrator; CSRF |
| `POST /api/v3/admin/builds/{job_id}/queue` | Body `{"action": "queue_move" or "queue_bump", "place": "front", "back", "before" or "after", "target_job_id": …, "reason": …}`: move a waiting job, or send a running release back to the queue. `target_job_id` only with `before` and `after`; 409 with the broker's reason when the job may not move (see `build-service/README.md` "Manual queue order") | Administrator; CSRF |
| `POST /api/v3/admin/builds/scheduler` with `{"action": "resource_history", "from": …, "to": …}` | Saved host readings and lane times of a range, in epoch seconds (see `build-service/README.md` "Resource history") | Administrator; CSRF |
| `GET /api/v3/admin/performance?window_days=` | Performance tracker: the broker's builder and auditor metrics for 7, 30 (default), 90 or 365 days, with each builder chat's agent and model, the report-only totals, disputes and waiting times | Administrator |
| `POST /api/v3/admin/performance/summary` | Body `{"window_days": …}`: start (or reuse, for unchanged numbers) a chat in which an assigned auditor agent (the report-only auditor last) writes the summary of that window's metrics; 409 when no auditor is assigned | Administrator; CSRF |

The run-log endpoint returns `session_id`, `run_id`, `events`, `cursor`,
and `has_more`. Pass its cursor as the next `after` value until
`has_more` is false. An empty page retains the requested cursor. The
events are private model and tool interactions, including arguments and
outputs; treat them as sensitive. It rejects a negative cursor with 400 and
an absent or mismatched run with 404. It never reads another session's rows.

The single-build endpoint returns `{"job": ...}` or 404. The job contains
durable status, phase, timestamps, at most 32 phase-history entries, a
sanitized log tail of at most 16 KiB, `log_truncated`, `log_bytes`, and
`rust_tests`. The Rust result reports `running`, `passed`,
`not_started`, `not_required`, `unconfirmed`, or `unavailable` as
recorded or conservatively inferred for older jobs. `passed` means the
locked tests completed in the tested image build; detailed test output was
not retained for older jobs. The protected broker removes its authorization
fingerprint before returning this projection. The dashboard remains limited
to its most recent 20 jobs; the single-job route can retrieve an older known ID.

## Calling sequence

1. Use the public HTTPS origin and sign in with an existing approved account.
   Retain the cookie and CSRF token in the calling client's protected state.
2. Create or choose a session, then submit a message with stable client IDs.
   Retry an uncertain POST with the **same ID and body**.
3. Poll the session snapshot or run-progress route using the returned run ID.
   A 202 receipt means admission, not a completed assistant answer. Stop when
   the run is terminal and read the persisted assistant message.
4. If authorized as administrator, page the selected run's private log or
   request a known build job result. Resolve approval-required runs through
   the existing authenticated approval UI/API; polling never approves a tool.

## Development setup

The API routes above are deployed through the protected broker release
workflow, not by hand. To change or verify them: open an isolated broker task,
apply the reviewed patch, run the locked tests, finish (preflight selects the
appropriate lane; a full `build_deploy` replaces the v3 containers and briefly
interrupts the public app), then verify both containers are healthy,
`/health/ready` responds, and an authenticated administrator can read a scoped
run log and a known build result. See `build-service/README.md` ("Agent guide:
releasing and monitoring"). Existing account login and permissions supply
access; no new credential or database access is required.

For an unattended client that only needs to converse, an operator may later
set `V3_MESSAGE_API_TOKEN` to an independently supplied, random 32–256
character printable ASCII value in the v3 deployment environment and replace
the v3 container. That optional step creates administrator machine access to
the three messaging routes only. It does not enable the orchestration routes
above. Do not put the token in a URL, source file, frontend asset, or log.

The v3 source lives in `/home/ar/webagent-dev3/code` on the development server.
A source change is not active until an authorized, tested release updates the
API and protected broker. This document does not enable the optional bearer
API.

Index: docs/index.md — generated at release from this file's front matter; set status or summary at the top instead.
