---
status: proposed
summary: Legacy backlog, design. Per-session context usage in session rows.
---

# Per-session context rings

Design for showing each session's context usage in the header session title, the
session shelf and the Sessions page, instead of the activity-only ring those rows
got in `9e7b2ea8f215beb372d6007ad9c5285bbb0dc132` (2026-12-10, task
`session-live-context-ring`). Recorded from user request u12; nothing is implemented.

## 1. Session rows show activity, not how full the context is

- **Status:** open (design only, no implementation authorised)
- **Category:** feature, performance, data design
- **Symptom:** the Chat options avatar carries a real context gauge
  (`contextRing()` / `paint()`: arc filled from the newest measured call, always
  visible, rotating only while the session is live). The rings added to the header
  title, the session shelf and the Sessions page title column in `9e7b2ea8` draw
  only while a row is live, and always as a fixed quarter arc
  (`stroke-dashoffset="${circ * 0.75}"` in `liveRingHTML()`). So no row shows how
  full another session's context is, and an idle session shows no ring at all.
  The user's question was whether that requires copying context numbers per session
  row, and how to do it without extra server load, unviewed recorded data or
  latency.
- **Evidence:** user request u12 (2026-12-10); `liveRingHTML(size = 18)` and
  `setLiveRing(avatar, live, size = 18)` in
  `web/chat/controls/session-dropdown/row.js`; callers
  `web/chat/controls/session-title/session-title.js` (`showSession`),
  `web/chat/session/shelf.js` (`rowFor`) and
  `web/pages/sessions/js/sessions-page.js` (`_renderTitleCell`).
- **Root cause (measured by reading, not by profiling):** the two numbers needed are
  `context_summary.envelope_bytes` and `context_controls.context_tokens` of the
  newest run. Both live inside the sealed `run_view:<run id>` document, which is the
  largest sealed record the app has; neither the sessions list nor the statistics
  page returns them.
  - `GET /api/v3/sessions` (`crates/modules/chat/host/api/sessions.rs:65`) unseals
    every `session:%` doc and runs `latest_run_status()` once per session
    (`crates/modules/chat/src/session.rs:352`) plus, for live rows,
    `live_run_summary()`. It is already N rows x small per-row queries.
  - `GET /api/v3/sessions/stats` (`crates/modules/chat/host/storage/session.rs:412`)
    adds, per row, a `COUNT(*)` on `chat` and an unseal of the small
    `session_usage:{sid}` doc — that is how `tokens_in` / `tokens_out` / `cost` are
    already shown.
  - `GET /api/v3/sessions/{id}/usage` (`crates/modules/chat/host/api/chat_controls.rs:122`)
    reads that same `session_usage:{sid}` doc and then
    `newest_run_view()` (`crates/modules/engine/src/repository.rs:462`), which
    selects one `run_view:` doc and **unseals the whole run record**. That is the
    real cost of getting a context reading today.
  - `run_index` is `(id, session_id, status, updated_at, enqueue_seq)`
    (`crates/modules/storage/src/pool.rs:238`) and is upserted on every status
    transition (`crates/modules/engine/src/repository.rs:229`).
- **Unknowns:** no timings were measured. The claim that per-row
  `newest_run_view()` would hurt is inferred from query and unseal counts, not from a
  benchmark. Cheapest observation: time `/sessions/stats` for an account with about
  100 sessions with and without a `newest_run_view()` in the loop.
- **Code locations:**
  - Ring building and painting: `web/chat/controls/session-dropdown/row.js`
    (`ringGeom`, `liveRingHTML`, `setLiveRing`), `row.css`
    (`.session-live-ring*`), `web/chat/controls/context-summary/context-summary.js`
    (`readingOf`, `paint`, `contextRing`; the fraction math to reuse).
  - Rows: `session-title.js` `showSession()`, `shelf.js` `rowFor()`,
    `sessions-page.js` `_renderTitleCell()`.
  - List and stats handlers: `crates/modules/chat/host/api/sessions.rs`
    (`sessions`, `add_live_runs`), `crates/modules/chat/host/storage/session.rs`
    (`session_statistics_page`), `crates/modules/chat/src/session.rs`
    (`ordered_sessions_status`, `latest_run_status`, `public_session`).
  - Run index and run views: `crates/modules/engine/src/repository.rs:229`
    (upsert) and `:462` (`newest_run_view`),
    `crates/modules/storage/src/pool.rs:238` (schema).

## 2. Proposed fix

### a. Project the two integers into `run_index` (server)

- Add `context_used_bytes INTEGER` and `context_ceiling_tokens INTEGER` to
  `run_index` (nullable; both NULL until a run measured a context).
- Populate them in the existing settle upsert at
  `crates/modules/engine/src/repository.rs:229`, from the same
  `context_summary` / `context_controls` the run record already carries. No extra
  write and no extra transaction: the row is already being updated on that
  transition.
- Return them from the `latest_run_status()` statement the list already runs per
  session, and from `session_statistics_page` (which reuses the same summaries), so
  both lists gain the field with **zero new queries and zero new unseals**; the
  payload grows by roughly 30 bytes per row.
- Grain matters: per run is immutable (a run's measured context never changes), so
  there is nothing to invalidate. When pruning removes a run, the number goes with
  the run it describes. This is the honest grain; the sessions table is not.

### b. Paint path (web)

- Replace the fixed-arc call with a reading: `setContextRing(avatar, reading, live,
  size)` where `reading` is `{ usedBytes, ceilingTokens }` or null.
  `fraction = used / max(1, ceiling)`, `strokeDashoffset = circ * (1 - fraction)`,
  `is-high` at `>= 0.9`, nothing drawn when there is no reading (matching the Chat
  options `is-empty` state) — the same math as `context-summary.js`.
- Static arc for every session; rotation only while `isLive(row)`. Reduced motion
  keeps disabling the animation.
- The **header needs no new data**: `chat:runs` already carries `context_summary`
  and `context_controls` for the open session, so the header ring can reuse the
  existing reading. Only the shelf and the Sessions page (other sessions) need the
  projection.
- Accessibility: the avatar stays `aria-hidden`; put the reading in the row's
  existing title/aria text ("Context used: N% (x of y tokens)"), not in a new node.

### c. Optional client paint cache

Later, and only if a cold offline or instant-repaint requirement appears: an
IndexedDB map keyed by `session_id + newest run id` (or `last_active_at`, already in
the payload) holding the two integers plus the fraction. The key changes exactly
when the number could, so it self-invalidates with no TTL. Partition by account id,
clear on sign-out, drop ids no longer in the list, keep it purely cosmetic (never
drive text or a decision from a cached value). A plain in-memory `Map` for the
page's lifetime gives most of the benefit for far less code; with the projection in
place IndexedDB saves no server load that matters (the list is one request either
way).

## 3. Alternatives considered and rejected

- **Context columns on the session document.** Cheap to read (the list unseals that
  doc anyway) but mutable derived state, a second source of truth, and it outlives
  the run if runs are pruned or the model ceiling moves. Rejected.
- **Read-time projection: call `newest_run_view()` in the list loop.** One line, but
  N decrypt-and-parse of whole run records on every list open, for every user, paid
  again on the next open even when nothing changed, and worst on the shelf because
  it reloads on open. Rejected.
- **Per-row `/sessions/{id}/usage` fetch from the browser** (visible rows only,
  IntersectionObserver, batched ids). No schema change, but N requests per open, a
  much larger response than needed, and it still unseals one run view per request.
  Only reasonable as a web-only stopgap if no backend release is acceptable, and
  then batched into one request for the visible set.
- **Store the reading in `localStorage`/IndexedDB only** (no server field ever). Gives
  a ring only for sessions this browser has opened. Rejected as the primary source.

## 4. Acceptance

- An idle session with a measured run shows a static arc matching its used fraction;
  a live one shows the same arc rotating; a session with no measured run shows no
  arc (not a quarter arc).
- The arc matches the Chat options ring for the same session within one run.
- The list and stats handlers issue no additional query per row versus today (verify
  by reading the handler and the SQL, or by counting queries in a test).
- Reduced motion: no rotation, arc still drawn.
- A browser test asserts: a row with a reading has `.session-live-ring` with the
  expected `stroke-dashoffset`, a row without one has no ring, and an idle row's ring
  carries no spin class.

## 5. Release lane

Rust storage plus web UI in one broker task: a `run_index` column change is a storage
schema change and follows `docs/build-protocol.md`; the full build is slow, so prove
it with `check=crate`, `check=check` (default and live), the affected module tests,
`fmt`, `clippy`, then the full `ui_test` gate. Update `docs/live-activity.md` (ring
meaning per surface) and its `docs/index.md` row in the same patch, plus any doc that
lists `run_index` columns.

## 6. Pitfalls

- Do not let a missing ceiling show as 0 %: no reading means no arc, not an empty one.
- Do not compute the fraction against the model's *window* when the run carries a
  ceiling; use `context_ceiling`/`context_tokens` as `context-summary.js` does.
- A run's `context_summary` is the *newest measured* call, not the current live call;
  the ring is a snapshot, so do not animate it as progress.
- Compaction or a model change only shows after the next run settles; do not
  recompute on the client.
- Keep the two columns out of any other projection (diagnostics, public run) unless a
  test asserts they stay numeric and allow-listed, as `public_context_summary`
  already is.
