---
status: current
summary: Special situations, label, files, tests and releases of the handover to the person
---

# Outside agents: special situations of the handover

> **Live.** The [overview](../outside-agents.md) wins where the two differ, and its [release list](releases.md) says what was built when.
> Read [security.md](security.md) before changing any part of this.

Sections 10, 12, 13 and 15 to 17 of the handover part. The words used here are explained in section 0 of [handover.md](handover.md).

## 10. Restart, repeat, two at once, switched off, cancel, rollback

| Event | Result |
|---|---|
| Restart while waiting | row and run are stored; links keep working; approval found as today |
| Crash after the answer, before the work goes on | approval: the queued run is claimed; panel: the outcome notice is still staged and is delivered |
| Crash after opening a panel, before the tool result | the retried call has the same `pending_id`, so the same request id; `open_in` changes nothing |
| The person presses twice, or on two devices | one `UPDATE … WHERE state='waiting'` wins. The same receipt gives the same answer; a different answer gets 409 "already answered" |
| Two tabs open one visitor link | one gets the credential, the other `link_used` |
| Two calls want a panel at once | the second replaces the first in one transaction; the first ends as `replaced` |
| Approve and stop at the same moment | both take the app gate as today; the first commit wins and the row follows the run |
| A way in, the app-wide switch or visitor access is switched off | connection not live: links `connection_ended`, page credentials refused at the next request and in the stream within 3 s. Waiting rows and their runs are cancelled by the connection part's end step. Members keep the chat in their list |
| Global shutoff | nothing runs; an approval is stored as today and runs when shutoff ends |
| Connection cancelled | as switched off, only that connection |
| Chat archived or deleted | page 404; waiting rows `cancelled` |
| Guest becomes a member | new generation: old page credentials and visitor links stop; new links are account links |
| Rollback to a release before this feature | tables stay unused. An approval decided there does not settle its row; `check_request` reconciles after the next release. `wahp_` tokens get 401. Staged outcome notices are ordinary background notices and are delivered. What an older loop does with a direct run is the run part's question (section 14) |

## 12. The label and the chat list

- `prepare_session_id` (`sessions.rs:433`) copies `outside_agent` from the server's own creation call only; a client's body never carries it (add to the refused fields).
  Title at creation: "NAME" plus date, so the reuse of untitled drafts (`:307`) never picks such a chat.
- `prepare_session_document` (`crates/modules/chat/src/session.rs:208`): the stored `outside_agent` always wins, like `main_chat`.
- `public_session` (`:133`) adds `outside_agent: {name, way}` without the connection id.
- `ordered_visible_sessions_status` (`crates/store-host/src/session.rs`, the `with_content` filter) also keeps chats with `outside_agent`: a direct chat may have no message.
- `fillBlock` (`web/chat/controls/session-dropdown/row.js`) shows a chip "NAME" with the hover and screen-reader text "NAME · Agent connection. The name is not verified." and the chat header shows it.
  Name: at most 60 characters, control and direction characters removed, plain text.
- "No user messages in it": text from the outside agent is shown as the outside agent's entry, never as the person's. What the person types on the handover page is theirs and is shown so.
- `rowFlag` shows "awaiting approval" for approvals. For other kinds the list route adds `needs_person: true` from an indexed count, and the row uses the same chip.

## 13. Problems found

1. **The visitor link breaks two rules of MCP URL elicitation** (no address that already carries access; the opener must be identified). The decision stands, so visitors get the link as
   plain text and people with an account get URL elicitation. A narrower use than the four forms for everybody.
2. **"Answered in the same transaction" cannot fully hold for website and Git grants**: section 4 gives the order and why a crash is harmless.
3. **`request_site` is on the `ledger_guarded` record rung**, so with the Tool guard on it asks twice. Kept: one rule (C1). `request_credential` is on the `ledger` rung (task widget-r1): it is recorded and asks only through its credential box.
4. **Parking breaks "task = run"**: switched off for outside runs, otherwise the caller waits for a run that already ended.
5. **An ask run waiting for approval keeps its person's slot** (`requester_quota.rs`, set-aside statuses; a Free owner has 2 for everybody). Settled: it gives the slot back while it waits and its `run_index` status stays `waiting_approval`, so no second run starts in the same chat (section 5). Direct calls are parked and give the slot back already.
6. **An outside message must not slip into the person's own active run**: settled, it is never queued; a busy chat answers "busy" (`protocols.md` 10.1).
7. **The approval route checks only the account**, so a wrongly admitted outside credential of the same person would be able to approve. Hence the check in every handler.
8. **The person panel is one slot that three unrelated features overwrite**: since F1 the overwritten request ends as `replaced` and the agent is told, in every chat.

## 15. Files

| Crate or folder | Change |
|---|---|
| `crates/modules/chat/person_requests` (made by F1) | tables 3.1 and 3.4, `open_in`, `settle_in`, `sync_run_in`, `approval_outcome` |
| `crates/modules/outside_agents` `src/` | delivery choice, texts, link token, states (pure) |
| `crates/modules/outside_agents` `host/` | tables 3.3, routes, `page_bearer`, `check_request`, `task_view`, `refuse_outside` |
| `crates/modules/engine` | one port method and its call; one condition in `scheduler.rs`; one in `policy.rs` |
| `crates/store-host` | port implementation; `followup_queue.rs`: request ids and `outside` on the entry, `resume_run_id`; form row in `atomic_admission_body` and `followup_submit`; `delegate_to_agent` slot check; list filter |
| `crates/modules/chat` | direct-chat branch in `send_message`; notice text and `outside`; stop; session fields; help request row |
| `crates/modules/storage/host` | form rows in `base_task.rs`; column `outside` in `requester_quota.rs` |
| `crates/modules/abilities/host`, `browser/host`, `git_hosts/host`, `src/api/git_hosts.rs`, the credential and `set_app_view` tools | `open_panel`, `close_panel` |
| `crates/modules/access` | `HandoverPage` |
| root `src/` | wiring only: router merge, one branch in `auth.rs`, one in `chat.rs` `events`, one column in `credential_routes.rs` |
| `web/handover/` (new), `web/chat/` | page; card texts, composer line, chip, "Let NAME continue" |
| docs | `docs/outside-agents.md` (one document for the feature), `security-spec.md`, `ui-journeys.md`, `workflow-foundation.md` (table owners), the skills of the changed tools |

## 16. Releases

The order across all parts is in [releases.md](releases.md), section 6. H5 is split there into H5a and H5b; H6 is built once, as P4.

All are off or unreachable until the way in is switched on, and each can be rolled back alone. Tests build their own data and need no idle app.

| # | Content | Tests | Finished when |
|---|---|---|---|
| H1 | `person_requests` and `outside_messages`, the port, slot given back, approvals, no parking, saved-approval condition | `approval_outcome` table (approve, deny, expiry, Auto, stop, re-ask, batch of 3 with 2 waiting); two approvals at once; ordinary runs write no row and add no statement; reconcile after a simulated old-release decision | a test run with `outside` gets exactly one row per question, settled in the same commit, and the statement count of ordinary run saves is unchanged |
| H2 | rows for panels, forms, help request; `resume_run_id`; `task_view` | per kind: open, repeat open, answer, dismiss, expiry, second panel replaces the first, crash between commit and delivery; two accounts; no credential value in row, notice, event or log | answering each kind in a test ask chat starts one next run and `task_view` follows it |
| H3 | links, page credential, routes, credential column, stream check | one use under 20 parallel tries; expired, used, replaced, settled, ended; `open` returns nothing but the chat id; exact allowed-route list; another chat's run and approval are 404; generation change ends the page; restore ends all rows | the route test shows only the listed routes open, and a revoked page's stream closes within 3 s |
| H4 | the page, visitor and account flow, card texts | page tests at 390 px and desktop width, light and dark: every state of 6.1; token gone from the address bar; reload continues; new tab does not; account link signed out, signed in, other account, and opened from another site | page tests pass at both widths; both flows by hand, all kinds, are part of P4, when a connection can make a link |
| H5 | label, chat list, typed messages, stop and continue | list keeps an empty direct chat; client cannot set the label; name with markup stays text; message delivered once, the same again on repeat; stop refuses the next call in every chat, label and way until "continue" | a typed message shows "Not read yet", then read, after the next call |
| H6 | `check_request`, delivery choice, `refuse_outside`, tools refuse `/handover` | delivery table, every row; foreign id equals unknown id; section 11, one test per row | with a recorded MCP client of each kind and an A2A client: refuse, approve, continue, result, for a visitor and a member |

H1 to H3 do not depend on the protocol endpoints. H6 needs them. Real-client check at the end: one connection from Claude, one from another MCP client, one A2A client.

## 17. Not verified

- How an A2A 1.0 client shows `AUTH_REQUIRED` text, and whether Claude shows a plain link as clickable: from the protocol notes, not tried.
- That `mountChat` with a restricted transport makes no other calls than the listed ones. The page test must record every refused call.
- Whether the web-fetch and MCP client tools refuse this app's own public address today. Section 11 assumes they do not.
- The one place where a chat's own records are deleted, for removing request rows with it; and the exact restore step that ends link rows.
- The statement cost of the extra port call; to be measured in H1 with the existing statement-count tests.
- That signing in from `/app?session_id=…` really opens that chat afterwards: read in the code's comments and handlers, not tried in a browser.
