---
status: current
summary: The page behind an outside agent's link, the person's messages and Stop, and why the agent cannot answer itself
covers: crates/modules/outside_agents/host/src/handover_page.rs, crates/modules/outside_agents/host/src/hold.rs, crates/modules/chat/host/api/session_stop.rs, web/handover/*, web/connect/parts.js, web/chat/session/outside-chat.js, web/admin/pages/components/needs-you-demo.js
---

# Outside agents: the link, its page, messages and Stop

> **Live.** The [overview](../outside-agents.md) wins where the two differ, and its [release list](releases.md) says what was built when.
> Read [security.md](security.md) before changing any part of this.

Sections 6, 9 and 11 of the handover part. The words used here are explained in section 0 of [handover.md](handover.md).

## 6. The link, the page, the page credential

### 6.1 Routes (new crate's own router; the root only merges it)

| Route | Who | Body | Success |
|---|---|---|---|
| `GET /handover` | anyone | | the page. `cache-control: no-store`, `referrer-policy: no-referrer`; the app's content policy already forbids framing |
| `POST /api/v3/handover/inspect` | anyone | `{token}` | visitor link: `{who:"visitor", state, agent:{name, avatar_color, avatar_image}, outside_name, outside_host, outside_checked, kind, need, expires_at}`; account link: `{who:"account", state}` and nothing else |
| `POST /api/v3/handover/visit` | anyone holding a visitor link | `{token}` | `{credential, expires_at, user_id, session_id, agent_id, request_id, agent, web_chat}`; spends the link. `agent` is its name and picture; `web_chat` holds the chat's look for phone and desktop with only the controls whose addresses this page may use |
| `GET /api/v3/handover/waiting` | an opened page, with its credential | | `{waiting: null}` or `{waiting: {kind, need}}`: the newest request that still waits in this chat. 401 once the page has ended |
| `POST /api/v3/handover/open` | anyone holding an account link | `{token}` | `{session_id}`; spends the link. No credential, no cookie, no chat content |

Refusals, always `{error, code}`:

| Code | Status | Sentence on the page |
|---|---|---|
| `link_unknown` | 404 | "This link is not valid. Ask your assistant for a new one." (also malformed or tampered) |
| `link_expired` | 410 | "This link has expired. Ask your assistant for a new one." |
| `link_used` | 410 | visitor: "This link was already used. Ask your assistant for a new one."; account: "… The chat is in your chat list." |
| `request_settled` | 409 | "This was already answered. Go back to your assistant." or "This request is no longer needed." |
| `connection_ended` | 410 | "This assistant is no longer connected." |
| `rate_limited` | 429 | with `retry-after` |

- Order of checks: shape, digest, end, expiry, use, connection live, request waiting. `inspect` never spends, so mail scanners and link previews do no harm.
- Spending is one statement: `UPDATE handover_links SET used_at=? WHERE token_hash=? AND used_at IS NULL AND ended_at IS NULL AND expires_at>? RETURNING …`.
- A person signed in with another account is told that the chat was deleted or belongs to another account; the link is spent.
- `visit` and `open` require a JSON body and the app's own `Origin`. `visit` also refuses unless the account is still a guest, and issues the page credential in the same `app.db`
  transaction, ending earlier page credentials of that chat. Limits: the address limit for `/api/` paths plus 10 tries a minute per link digest
  (`request_limits.rs:68 count`).
- Tokens travel only after `#` and in POST bodies and are never logged; `need` and `outside_name` are plain text, set with `textContent`.

### 6.2 The page

Files: `web/handover/handover.html`, `.js`, `.css`. First script line: read `location.hash`, then `history.replaceState` without it (pattern
`web/shell/sign-in/email-link.js:1-9`). The page depends on no hover and no width-specific logic: one card, at most 420 px wide, buttons at least 44 px high.

**The look** is that of the page where a person connects an outside agent: both draw the asking app, the arrow and the agent with `web/connect/parts.js` and `web/connect/connect.css`. The title is "claude.ai needs you" where the app's address is proven, else "An app needs you" with the warning "We could not verify this app. It says its name is “NAME”. Continue only if you started this yourself."; below it "For your chat with AGENT". The app's own picture comes from `GET /outside-agents/chats/{sid}/icon`, asked apart because the app's site may be slow, and only for a proven app. The Components page draws every state with samples (`web/admin/pages/components/needs-you-demo.js`).

**No step before the question.** A visitor's link shows what waits at once: the page asks what the link is for (`inspect`, which uses nothing up), waits until somebody looks at it, since a browser may load a page unseen, and then opens it (`visit`). Until 2026-12-27 a card with the button "Open" stood before it.
**Above every credential and Git access field on this page:** "What you type here goes to the visitor connection of ADDRESS (or: this app), not to an account of yours. Only continue if you started this yourself." The page adds this line; the panel itself is the app's own.
Reason: the holder of a visitor connection can send its link to a stranger, and the page stands on the app's own address (risk 10 of the overview, question 8).

**The page shows only what waits, not the chat** (user, 2026-12-25: fast and light). A visitor's credential goes to `sessionStorage`, and `web/handover/panel-page.js` draws the waiting approval, credential, Git access or website panel, question, or "Let NAME continue" with the chat's own panels
(`web/chat/panels/panels.js`, `web/chat/session/outside-chat.js` `continueCard`). It loads none of the chat's files and reads `GET /sessions/{id}?view=panels`, which reads no message; its `outside` holds `held`, `followed`, the app's `name`, `host` and `checked`, and the `agent`. It reads again after every answer and every 4 seconds while the page is looked at, so what is asked next appears by itself.
Files cannot be added to an answer here; that needs the full chat.

**After the last answer** the page says "All done" and one of two lines: "ADDRESS goes on by itself." when the outside agent waits for the answer at that moment (`followed`: a `check_request`, a task being read, or up to 20 seconds after one; kept in memory, `host/src/following.rs`), else "Go back to ADDRESS and say that you are done." It counts "Closing in 3" down and closes its tab. "Keep this page open" stops that, and so does anything new that is asked. A browser closes only tabs that a link or a page opened; where it refuses, the page says "You can close this tab."

"Open the full chat": for a visitor `web/handover/full-chat.js` then loads the ordinary chat into the same page: `mountChat(host, 'mobile' | 'desktop', agent, transport)`
(`web/chat/chat.js`) with the transport shape of the website widget (`web/embed/embed-app.js`: `request`, `createStream` over `createFetchStream`, `resolveAsset`,
`connect:false`), then `host.attachChat(row)`. The transport sets `keepCopy: false`, so neither the chat nor text typed but not sent is kept in this browser's own storage.
Above the chat a bar shows "Waiting for you: NEED", then "Nothing is waiting for you now. You can go back to ADDRESS."
When a file cannot be loaded, the page says so and offers "Try again", which reloads it: the link is not needed again. A reload in the same tab continues; closing the tab ends access.

Person with an account: signed in, the panel shows at once, without a press; the link is spent then, and a reload in the same tab goes on. "Open the full chat" goes to `/app?session_id=…`. Somebody who is signed out, or a guest, first sees "An assistant you connected needs you. Sign in to see what it needs." (no name: nobody has signed in yet). The link waits in this tab's
storage until then, unspent. Signed in with another account, the page says that the chat is not available. The page also avoids a trap: the sign-in cookie is SameSite=Strict and is not sent when another site opens `/app` directly; to requests from `/handover` it is.

The three cards that say "Tell the agent …" (`chat-action-panel.js:197, 233, 311`) are corrected in F1 for every chat. The composer of a direct chat says "Message NAME" with the line "NAME reads this with its next step."
A direct call writes no message, so its question and its line of tool calls belong to no message of the chat. The page shows a question after what the person had typed when it was asked, else first of all (`web/chat/transcript/placement.js`), and the calls after what the person had typed when they began (`web/chat/elements/index.js`, for administrators as everywhere; the newest 2,000 journal steps when the page opens). `web/chat/session/outside-chat.js` marks the list (`data-direct`).

### 6.3 The page credential on the existing chat routes

New `CredentialKind::HandoverPage`, name `handover_page` (`crates/modules/access/src/identity.rs`), listed in `restricted()` and `restricted_document()`:
no administrator power, no settings.
`src/api/auth.rs:95` gets one branch before `embed::bearer`: a token starting `wahp_` goes to the new crate's `page_bearer`, which on **every** request
checks digest, end, account active, still guest, same generation, chat active, connection live, agent open to visitors, and then builds the
identity as `embed.rs:1500` does (`auth_epoch: None`).

`src/api/credential_routes.rs` gets a third column, empty by default. A test asserts this list exactly:

| Allowed | Methods |
|---|---|
| `sessions/{id}`, `/events`, `/controls`, `/background`, `/usage` | GET |
| `sessions/{id}/messages`, `/stop`, `/visit`, `/attachments` | POST |
| `sessions/{id}/attachments/{aid}`, `/content` | GET |
| `sessions/{id}/components/{cid}/answer`, `/dismiss` | POST |
| `runs/{id}/{action}`, `approvals/{id}/decision` | POST |
| `core/vault/{sid}/{name}` | POST DELETE |
| `git-hosts/grants`, `git-hosts/grants/dismiss` | POST |
| `git-hosts/grants/{id}`, only the grant that this chat's open "Remove access" request names | DELETE |
| `outside-agents/chats/{sid}/continue` (new, with H5b) | POST |
| `outside-agents/chats/{sid}/icon`: the app's picture | GET |

Everything else is refused: chat list, search, new chat, archive, undo, fork, mode, model, any other Git revoke, `browser/site-request`, saved approvals, account.
`page_bearer` compares the path's chat with the credential's chat; for `runs/…` and `approvals/…` it reads the run and compares its chat; the Git
routes carry the chat in the body, so their handlers compare `session` with the credential's chat. An answer for another
chat is 404. `remember` is refused in `tool_approval.rs` for this kind.
The open event stream re-reads its credential every 3 s (`src/api/chat.rs:140`): one branch calls the same live check.

Life of a page credential: 1 hour from opening, fixed (P; alternative: until the request is settled). It also ends on a newer opened link, connection end, guest
deletion, or a changed generation (a guest who registers).

## 9. Typed messages and stop

### Typed messages

| Chat | What happens |
|---|---|
| ask chat, no run active | normal message, the app's agent answers in the chat. It is the person's own run (no `outside`). The caller is not told; the agent knows it when the caller writes again |
| ask chat, a run active | goes into that run at its next step, as today. While an approval waits it is read after the decision (section 5) |
| direct chat | stored as the person's own row; **no run, no model**. Delivered with the next tool result, `check_request` or status read |

Direct chat, exactly (H5b): in `send_message` (`message_admission.rs`) a chat with `outside_agent.way == "mcp_tools"` has no message queue and takes the path that stores a message
without a run (kind `human_message`), the only use of that path, with the result `{"run_id":null,"delivered_to":"outside_agent"}`. `admit_shared_message_in` (`crates/store-host/src/participation.rs`) inserts the
`outside_messages` row in the same transaction. A form answered in a direct chat takes the same path and ends its request there. Only the words of the chat's own person are delivered; what somebody who joined the chat writes stays in the chat.
`/compact` is refused: no model has a history there.

Delivery: `messages::take(store, sid, answer)`, with `answer` the digest of the call or status read, marks the oldest unread messages and returns them with their file names. A repeat of the same call gets the same ones, and two answers at once never carry the same one.
At most 20 messages and 8,000 characters per answer (a longer single message goes alone); the rest go with the next. A message taken back with Undo is not delivered. They stand in their own
field, "Messages from the person since your last step", never mixed into a tool's output. The page shows "Not read yet" until delivered; it reads that with its ordinary status read, so the words go at most 15 s later.

The chat's snapshot carries `outside: {unread: [message id], held: request id or null}`, for the chat's own person and only in an outside chat.

### Stop

Stop is the existing `session_stop.rs` stop, `POST /sessions/{id}/stop`, and a typed "stop", which works although nothing runs in the chat. The Stop button of an outside chat calls it (in other chats the button cancels the run only). The button shows while something runs in the chat, as everywhere; between two calls the person types "stop". In an outside chat Stop also:
1. cancels running and waiting work; waiting rows become `cancelled` through `index_run_after`;
2. **stops this client's other open work too**, in all its chats and ways, for this person and agent: `webagent_app_runs::stop_connection_runs(caller, connections, cause)` cancels every unfinished run whose `run.outside` names one of them, and ends their background tasks. A write in progress goes to recovery. The person's own runs go on;
3. writes, before it stops anything, one `continue` request with `hold_key` = digest(agent, the client's `client_key`, `access-data.md` 4.2). While it waits, every start of work by that client for this person and agent is refused right after `admit_call`, whatever chat, label, way or connection it uses: a message, an A2A message, a direct call, with or without a chat id.
   Answer: "The person stopped this. Ask them. If they want you to go on, give them this link." The link opens the chat in which Stop was pressed. `check_request` and `cancel_request` still work.

Holding only that one chat would mean nothing: a caller could leave out `chat_id` or change `_conversation` and go on a second later. The other side of the rule: any customer of a business who presses Stop holds the business's whole connection (the overview section 4).
Every start asks `webagent_outside_agents_host::held(store, tx, connection)` inside the transaction that stores the work (P1, R5), so none slips in beside a Stop. It costs two indexed look-ups: the connection's client, then the hold.
Archiving the chat keeps the hold. Deleting the chat in which Stop was pressed ends it, because its requests go with it.

The person lets it go on with "Let NAME continue" in the chat: `POST /api/v3/outside-agents/chats/{sid}/continue`, `{request_id}` → `{state:"completed"}`; only `Person` or
`HandoverPage`. It works in every chat of that client; another chat, a hidden one and an unknown request answer "Session not found". Pressed again it says the same. It has no expiry. Ending the connection for good is the connection list (identity part).

## 11. The outside agent can never answer its own request

| Path | Closed by | Test |
|---|---|---|
| The connection's token on the app's routes | accepted on no existing `/api/v3` route | route table test, every row |
| Same, if a row were ever added by mistake | `refuse_outside(identity)` at the start of approval, vault save and dismiss, site, Git create and dismiss, form answer and dismiss, continue, saved approvals, and mode | one test per handler with that identity |
| `check_request`, the `accept` of a link, task updates | read only; no code path from them to `settle_in` | after each, the row is still `waiting` |
| A filled-in form or choice (`protocols.md` 6.2) | taken for a waiting form of this line only, never for an approval, credential, Git or website access; marked `answered_through`, so the Tool guard does not read it as the person's own request | an account and a visitor, in a call and in a task; closed, and a value that is not on the list |
| The app's own signed-in browser (Browser Control) | already read-only (`identity.rs` `refuses_method`) | existing test. `handover/visit` is public, so its address is refused to that browser as in the row on fetching tools |
| `test_login` | signs in only as test accounts, whose chats are their own; a link of another account opens nothing for them | refusal test |
| Browser extension tools | refuse this app's whole own address (`check_action` in `crates/modules/browser/src/lib.rs`) | `/handover` is in its test |
| The server's browser and other fetching tools opening the visitor link | the link is created after the tool call returned and is never put in a tool result, the chat or the model's context; **the outside agent has it, though, and could pass it to such a tool** → the app's browser (`browser_read` and links it follows) and `web_read` refuse this app's `/handover` path with one shared check, `opens_handover` in `crates/modules/browser/src/lib.rs` | test per tool |
| Mode or permission changes that remove the question | entering Auto needs the person's approval by its own rule (`set_execution_mode`'s tool skill); the permission and settings tools marked critical wait for the person while the Tool guard is on. With the guard off they follow the mode, as for the app's own agent (C1): the owner's choice, stated on the consent page | `set_execution_mode` to Auto from an outside call waits for the person; one test per permission tool, guard on and off |
| Sending a "yes" by `message_session` | a message never decides an approval | test |
| Work begun by the run (sub-agent, opened chat, sent message, automation, `watch_sessions`, a notice in an ask chat) | carries `run.outside` with `kind: "child"` (`direct-tools.md` 6.3, 15): its critical calls wait for the person, and it ends with the connection | one test per source, also with the connection cancelled first |

What this cannot close, to be written into `docs/security-spec.md` with name and date:
- an outside agent with a browser can press the button on a visitor link (accepted by the user);
- an outside agent that controls the **person's own signed-in browser** can press Approve in the app. The app cannot tell it from the person (question 7 of the overview);
- an administrator who approves a `shell` or terminal call hands over what that shell can reach. The approval of that call is the barrier.
