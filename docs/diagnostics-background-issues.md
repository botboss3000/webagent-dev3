---
status: planned
summary: Background-issue capture. Live - the server routes and archive. Planned (issue #463) - the browser tracker this page describes, which is not in the current web pages.
covers: src/diagnostics_plugin/background.rs, src/plugin_packages/diagnostics/background.rs, src/plugin_packages/diagnostics/config.rs
---

# Background issue diagnostics and toast recovery

## Current state

The server side is live: the two browser routes, the `app_background` archive category and the
settings below. Planned, not built: the browser side, the tracker that opens and clears toasts for
failed background requests. It is not in the current `web/` pages, so nothing sends reports today
(issue #463). The sections on independent issues and bounded delivery describe that tracker as
designed; a port must follow them.

## Configuration and package lifecycle

The installed package owns its settings file, diagnostics.json in the checkout's plugins/diagnostics
folder (not tracked in Git); `logs.db` lives in `/state/diagnostics/` (`bridge::data_folder()`).
The source template is `src/plugin_packages/diagnostics/diagnostics.json`.
`bridge::folder()` normally resolves `/code/plugins/diagnostics`; `V3_PLUGIN_TEST_ROOT` is an isolated-test override.
The loop reads settings through the UID-checked socket. Both Rust schemas must agree.

```json
"background_issues": {"enabled": true, "show_toasts": true, "cleared_toast_seconds": 3}
```

`/enabled` is the master capture switch; `/background_issues/enabled` selects browser observations.
`/background_issues/show_toasts` changes presentation independently. Both nested defaults are true,
and the shipped template has the master capture default `true` (the Rust-side
default for cleared-toast seconds is 3). `/background_issues/cleared_toast_seconds`
(0–3600, default 3) is how long a recovered issue stays as "(Cleared N)"; 0 removes it at once. Hidden mode retains logging when its separate
authorization/configuration gates permit capture. Visibility never grants capture permission.
`V3_DIAGNOSTICS_ENABLED=false` disables host capture. No new settings editor is added.

Atomically replace installed settings, preserving unrelated fields and ownership. Host settings
and browser presentation each refresh every five seconds. Missing/invalid settings disable capture;
presentation conservatively defaults to visible.

The API supervisor checks the installed executable every two seconds. A new image does not replace
an already installed executable: install the exact tested artifact explicitly, retain rollback material
and verify the running child identity. UID 1100 must create SQLite/WAL files in the package directory.
Probe child PID/executable files as the actual application UID; container root may lack DAC capabilities.

## Independent issues and recovery

Planned, browser side (not in the current pages, see **Current state**): the shell created one tracker
and injected it into the authenticated main chat panel. An episode is keyed by operation/session and has one UUID shared by opening and resolution. Repeated
failures update local text/count. Matching success removes that episode and emits resolution; unrelated
success or clearing action feedback does not. Session selection only filters visibility, never recovery.
Global episodes remain visible across selections. Stop/sign-out clears local state and fences tracker
transport without inventing recovery. The embedded bearer widget retains its existing feedback.

| Operation | Owner and matching success |
| --- | --- |
| `usage` | Usage `refresh`: current-session usage fetch |
| `message_statistics` | Panel `refreshGutterRuns`: current statistics/runs fetch |
| `session_controls` | Controls `load`: successful refresh; explicit mutations propagate refresh failure |
| `shared_controls` | Sharing `load`: successful refresh; existing three-second polling retries |
| `shared_snapshot` | Sharing `onState`: current shared snapshot |
| `chat_sync` | Client `recover`: matching-session snapshot synchronization |
| `history_refresh` | `reopenHistory`: generation-matching background history reopen |
| `read_ack` | `queueRead`: successful acknowledgement; three-second retry while relevant and visible |
| `manager_status` | Review timer: successful manager-state fetch |
| `status_poll` | Shell global status poll: successful status response; late callbacks need authentication-generation and request-sequence fencing |
| `sessions_list` | `sessions`: successful current list generation |
| `activity_display` | `paintActivity`: next successful relevant render |
| `media_display` | Next successful relevant media display |
| `transcript_position` | Next successful relevant positioning callback |

Display failures retry when their relevant path runs again; autonomous retry is not promised for every
failure. Activity rendering has one lifecycle owner, preventing an outer caller from falsely resolving
a caught render error. Session usage, snapshots, list/history callbacks fence stale generations.
Read acknowledgement resolves before the separate list refresh, which owns its own failure.

## Bounded delivery and authenticated API

The browser retains at most 128 active episodes and a 100-item delivery budget, reserving a resolution
slot for each admitted opening. Delivery is serial and retries transient failures up to three attempts.
Stable episode/event identity permits ACK-lost replay. Rejected/discarded openings suppress later
resolutions. Capture disablement discards queued capture state; re-enabling mid-episode does not
create an unmatched resolution. Stop/start fences in-flight tracker transport.

Logging is bounded observation evidence, not guaranteed delivery or recovery authority. Teardown,
capture disablement, capacity eviction or exhausted transport retries can leave an opening without
a resolution. Retention may remove either row. Missing resolution is not proof of an active failure.

- `GET /api/v3/diagnostics/background/config`: browser authentication; effective caller-specific capture, `show_toasts` and `cleared_toast_seconds`.
- `POST /api/v3/diagnostics/background/events`: browser authentication, normal CSRF/origin checks and additional original fixed `admin` administrator authority; 2,048-byte body limit and unknown-field rejection.
- `GET /api/v3/admin/diagnostics?category=app_background`: existing fixed-admin archive reader and bounded pagination.
- `GET /api/v3/admin/diagnostics/status`: existing status plus background switches and config adoption.

Reports accept UUID `issue_id`, `issue_opened|issue_resolved`, an operation from the table, optional
session UUID and HTTP status 100–599, repeat count 1–1,000,000 and duration 0–31,536,000,000 ms.
Local error text stays in the display; raw messages, URLs, headers, credentials and model/tool text
are not accepted observation fields. Another administrator cannot report/read fixed-admin evidence.

The host attaches trusted owner/category/level/config digest. A session found in its caller-scoped
store becomes indexed `session_id`; a missing/deleted session retains only the untrusted
`client_session_id` claim. Neither field grants session access or independently proves recovery.

Reports directly await `bridge::send`, bypassing the host mpsc recorder queue. The standalone process
checks Unix peer identity, current config digest, owner and capture gates, executes SQLite insertion
and sends ACK byte 1. HTTP then returns `accepted:true`; disabled/unavailable capture can return false.
The partial unique index on `(issue_id,event)` for retained `app_background` rows makes duplicate
inserts no-ops that still ACK. Deduplication is not permanent exactly-once storage after retention.
Existing age/row retention and pruning apply.

## Where the code is

| Functions | Purpose |
| --- | --- |
| `IssueEvent::validate` (`src/plugin_packages/diagnostics/background.rs`) | Enforce operation/event/UUID/numeric bounds; the schema rejects unknown fields |
| `configuration`, `report`, `router` (`src/diagnostics_plugin/background.rs`) | Expose effective policy; authorize and ACK observations; register the bounded no-store routes |
| `background_router` (`src/diagnostics_plugin/mod.rs`, `src/diagnostics.rs`) | Merge the browser routes, or an empty router when diagnostics is compiled out |
| `BackgroundIssues` (`src/plugin_packages/diagnostics/config.rs`) | Nested defaults shared by host and package |
| `permits`, `status_value` (`src/plugin_packages/diagnostics/recorder.rs`) | Apply master/category gates; expose status |
| `handle`, `open`, `prune` (`src/plugin_packages/diagnostics/server.rs`) | Authenticate and ACK inserts, set up the archive and its duplicate index, enforce retention |
