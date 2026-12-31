---
status: current
summary: Outside agents - what was released, the clients tried and what they do, questions and review record
---

# Outside agents: releases, clients and questions

> **Live.** Part of the [overview](../outside-agents.md), which says what is built and links every other page.

Sections 6, 7, 10 and 11 of the overview. `ENG` = `crates/modules/engine/src`, `CHAT` = `crates/modules/chat/host`.

## 6. Releases

Each is one broker task, reviewed, with its checks passed on unchanged inputs. All of them except F1 change nothing for users until the app-wide switch and a level switch are on. "Rollback: plain" = the older release ignores what was added.
No release waits for a live test, and none needs an idle app or a place ahead of others in the queue. New crates add one line each to the root `Cargo.toml`; when two tasks collide there, only those lines are redone.

| # | Scope | Main files | Tests | Finished when | Needs | Rollback |
| --- | --- | --- | --- | --- | --- | --- |
| **F1** ✅ done | Requests to the person finish by themselves, in the app's own chats | new `crates/modules/chat/person_requests`; `crates/modules/abilities/host/{vault.rs,storage/src/vault.rs}`; `request_credential.rs`, `set_app_view.rs`; `src/api/git_hosts.rs`; `git_hosts/host`; `browser/host/browser.rs`; `storage/host/src/base_task.rs`; `crates/store-host/src/{session_messaging,followup_queue}.rs`; `CHAT/session_messaging.rs`, `CHAT/api/message_admission.rs`; `CHAT/storage/shared_chat.rs`; `web/chat/core/chat-action-panel.js:197, 233, 311`; the request tools' skills; docs | per kind: save, refuse, replaced, already saved, pressed twice, crash after commit, restart; agent idle and running; **guest with no messages left: delivered**; ask-close-ask ends at one message's step limit; `set_app_view` twice, before and after a credential request: no notice, the open form stays; `delegate_to_agent` still commits; no secret in the notice | in a test chat, saving a credential starts the agent's next step without a message | - | plain; staged notices are ordinary ones |
| **F2** | Dropped: the user wants no further `ledger_guarded` marks for now (question 2) | - | - | - | - | - |
| **A1** ✅ done | Level field and settings section, no reader. **Alone and early.** The section is not written to `policy.json` and not offered in All Settings until something reads it | `crates/modules/access/src/{outside_access,capabilities,configuration}.rs`, `config/access/policy.settings.json` | saved levels byte-equal; missing or broken section is off | live, levels unchanged | - | plain while no switch is on; **once one is on, switch all ways off first**: older code refuses the unknown field and that agent's levels would not load |
| **A2** ✅ done | Credential kind of a connection; five handlers refuse it | `crates/modules/access/src/identity.rs`, the five handlers | kind against every route | existing sign-in tests unchanged | - | plain |
| **R1** ✅ done | Two moves without behaviour change: list of offered tools, message-count functions | `ENG/runtime/offered.rs`, `webagent-app-access` | tool list byte-equal over levels and modes | a normal chat shows the same tools | - | plain |
| **R2** ✅ done | Engine rules for outside runs, **by kind**. `call`: never a model, stopped means cancelled. All kinds: critical by the guard, ledger origin, the live check beside or in place of the model grant; without R3 that check says no (design R2 and R3) | `ENG/runtime/{outside,run,batch,mod,policy,ports}.rs`, `ENG/tools/dispatch.rs`, `crates/modules/actions`, `crates/store-host` | `direct-tools.md` 13, rows 1-3; a run of kind `ask` or `child` keeps its model steps and its ordinary model grant | nothing can create such a run yet; tests pass | - | plain |
| **H1** ✅ done | Tables `person_requests` and `outside_messages` with their functions; stored requests for approvals; an outside run that waits is not parked and gives its slot back | `/person_requests`; `ENG/ports.rs`; `ENG/runtime/scheduler.rs`; `store-host/src/engine.rs`; `storage/host/src/requester_quota.rs` | outcome table; two at once; ordinary runs gain no statement; the slot row of section 5 | one row per question, settled in the same commit | F1 | plain; an approval decided by the older release is settled at the next read, and an older release holds the slot while a card waits, as today |
| **A3** ✅ done | Connections, tokens, lines, refresh, cancel, live check, end when the level is raised. Nothing mounted | new rules and `/host` crates | two at once, restart, replay, line kept on renewal, level raised, both chains of a double refresh | store tests pass | A1, A2 | plain |
| **H2** ✅ done | Requests for panels, forms and help; which run received the answer; `task_view` | F1's functions, `base_task.rs`, `CHAT/session_messaging.rs`, `crates/store-host/src/followup_queue.rs` | per kind; crash; two accounts; the person answers before the asking run ends (the finished reply is reported); a typed message waiting beside the notice | an answer in a test ask chat starts one run and `task_view` follows it | F1, H1 | plain |
| **R3** ✅ done | The live check of outside runs, and work they cause: `outside_allowed` for every kind and way; marks on opened chats, sub-agents, sent messages, automations, and on every run a notice starts in an ask chat | `crates/modules/chat/access`; `CHAT/session_messaging.rs`; `store-host/src/session_messaging.rs`; `crates/modules/extensions/host/modules.rs`; `abilities/Core/automation/service/engine.rs`; `/host` (`carried_on`) | section 5's rows "Rights are live", "Work caused earlier" and the watch in "Critical tools"; one test per notice source | tests pass, with whole direct calls run through the loop, also over a restart (before R3 every one is refused); nothing can create such a run yet | A3, R2, H2, H5a | plain while nothing is on; an older automation service drops the mark from an automation it changes, so cancel the connections first |
| **H5a** ✅ done | Label: chat field, list, chip; empty direct chats are listed | `CHAT/api/sessions.rs`, `store-host/src/session.rs`, session row | a client cannot set it; markup stays text; phone and desktop | a labelled test chat shows at both widths | - | plain; the label is not drawn |
| **R4** ✅ done | Notices and builds in a direct chat never start a model; a notice in the person's own chat for work an outside agent caused keeps its mark | `CHAT/session_messaging.rs`, `CHAT/api/message_admission.rs`, `person_requests/src/messages.rs`, `store-host/src/{followup_queue,actions_ledger}.rs`, `ENG/runtime/recovery.rs` | each notice source: stored, 0 model calls; a build result lands in the call; the person's own notice beside an outside agent's | tests pass | R2, H1, H5a | plain |
| **A4** ✅ done | Sign-in documents, registration, token addresses, shared https request | rules, `/host`, `request_limits.rs`, route table | switch off: 404 or 503; a scripted client registers | documents served in tests | A3 | plain |
| **A5** ✅ done | Consent page for signed-in people | `web/connect/`, `web/shell/sign-in/sign-in.js`, `/host` | connect, call, refresh, cancel; phone and desktop | a scripted client completes it | A4 | plain |
| **A6** ✅ done | Visitors: return cookie, own cap, clean-up. Outside guests neither use nor need one of the agent's 30-day people places | `/host`, `accounts/src/guest_log.rs`, `guest_retention.rs`, `requester_quota.rs` (`agent_admission`) | C4 rows of section 5; app and widget caps unchanged; 20 outside guests on a Free owner's agent leave its 20 people places free; no guest is removed while its connection is open | reconnect returns the same guest | A5, H5a | plain; outside guests stay ordinary guests |
| **H3** ✅ done | Links, page credential, allowed routes | `/host`, `src/api/{auth,chat,credential_routes}.rs`, `access/src/identity.rs` | one use under 20 tries; exact route list; other chats 404; "Remove access" only for the grant this chat's open request names | only the listed routes open | A3, H1 | plain |
| **H4** ✅ done | Handover page, visitor and account | `web/handover/` | every state at 390 px and desktop, light and dark; reload; other account; the sentence above a credential field | page tests pass at both widths (by hand on dev in P4, when a connection can make a link) | H2, H3 | plain |
| **H5b** ✅ done | Typed messages to the outside agent; Stop for the whole client and "Let NAME continue"; `stop_connection_runs` | `CHAT/api/message_admission.rs`, `session_stop.rs`, composer, `crates/app-runs` | delivered once; the Stop row of section 5; the person's own runs go on | "Not read yet" turns to read | A3, H1, H5a | plain |
| **R5** ✅ done | Direct calls: start, repeat, bursts, limits, waiting, parts, tool list; full text from `load_skill`; a direct call counts as use of a guest's chat | new `/run` crate; `skills_adapter.rs`; `src/api/accounts/guest_retention.rs` | rest of `direct-tools.md` 13; cancel during a write, and just after the result was saved; a guest with daily direct calls for 31 days keeps chat and guest; time per call recorded | tests pass; no route calls it | R1, R3, R4 | `direct-tools.md` 12: nothing runs, a call shows as "not run" |
| **P1** ✅ done | Asks: crate, `outside_ask`, `ChatPort` | new `/protocols` crate, `CHAT/api/outside_port.rs`, `send_message` | "stop" is asked, busy refused, repeat gives one run; an agent with only one way on still answers asks of that way; connection ended in the middle of an ask stops it | a test ask runs and is read back | R3 | plain; running asks finish as ordinary runs |
| **P2** ✅ done | `/agent/{agent}/mcp`, text form | `/protocols` | `protocols.md` 2-4, 9, 11 | Inspector and Claude Code get an answer on dev | A5, P1, H5b | plain |
| **P3** ✅ done | `/agent/{agent}/mcp-tools`, text form (the address of its own went on 2026-12-26: 3.4) | `/protocols` | `protocols.md` 5, per level | Claude Code loads a guide and runs a reading tool | A5, R5, H5b | plain |
| **P4** ✅ done | Waiting for the person over MCP: text, URL elicitation, tasks | `/protocols`, `outside_task`; tools refuse `/handover` | all capability combinations, visitor and account; a `decline` leaves the request open | an approval and a credential request finished by the person, as visitor and as account, at phone and desktop width; the caller gets the result | A6, H4, P2, P3 | plain; ids stay readable later |
| **P5** ✅ done | A2A: card, tasks, streaming, files | `/protocols` | `protocols.md` 7 | `a2a-sdk` script and required compatibility rows pass | A6, P1, H5b | plain |
| **P6** ✅ done | A2A waiting for the person | `/protocols` | 7.4 there; renewed links; a link opened and its page lost: a new one after 5 minutes | the same approval through `a2a-sdk` | H4, P5 | plain |
| **P7** ✅ done | A2A call-backs | `/protocols` | sections 8 and 12 there | the test receiver gets the final answer; without the code, nothing | P5 | plain; waiting deliveries go out later |
| **A7** ✅ done | The person's list and cancel on the Account page; the work of every ended connection is stopped; restore step | `/host` (`connections.rs`, `service.rs`), `person_requests/src/requests.rs`, `web/components/connected-agents/`, `docs/restore-development.md` | cancel stops that connection's run and not the person's own | done at both widths | H3, H5b (R5's calls stop as runs) | plain |
| **A8** ✅ done | Card on the Abilities page; address block ("How people connect" since 2026-12-26); the app-wide switch in All Settings | `web/pages/agent/abilities/{outside-access,connect-assistant}.js`, `/host` `card.rs`, `config/access/` | save, draft, both widths; guard text follows the setting | a level without the way gets 403 | A1, P2, P3, P5 | plain |
| **P8** | Real-client acceptance (section 7), docs current, list of clients that work | `docs/outside-agents.md`, recorded requests in tests | section 7 | the user has the list and decides on the switch | all | - |

**In parallel:**

1. F1 first. A1 beside it (they share no file).
2. Four lanes: **access** A2, A3, A4, A5, A6 · **run** R1, R2, then R3 and R4, then R5 · **handover** H1, H2, H3, H4 · **chat** H5a, H5b. The lanes meet at R3 (needs A3, H2 and H5a) and at A6 and H5b (need H5a).
3. After P1: **MCP** P2, P3, P4 beside **A2A** P5, P6, P7 (question 9). A7 and A8 beside them. P8 last.

R2 and R4 both edit `run.rs`; F1, R4, H5b and P1 edit `message_admission.rs`; F1, H2, R3 and R4 edit `CHAT/session_messaging.rs`; H1 and A6 edit `requester_quota.rs`: within each group, one after another.

## 7. Live test plan

On the development app, with two test agents made for this: one owned by the shared test account (steps 1-3, 5-7), and one owned by the development administrator login (step 4), because an ordinary user's agent has no administrator tools. Levels and Tool guard are changed only on these two; the default agent is not touched. The test session removes the second agent at the end. All in chats made by the test. No existing chat is opened, no in-app agent does the work, and nothing needs an idle app. The app-wide switch is one yes/no, so during the test only the two test agents
have a level switch on. The sidekick's test app is not used, except that a small call-back receiver may run on that computer.

| Step | What is seen once |
| --- | --- |
| 1. After F1 | in a test chat: credential saved, refused and replaced; Git and website access allowed; a form dismissed. The agent goes on by itself each time |
| 2. Visitor | connect, ask, visitor link, approval, credential, typed message, stop (a new chat is refused too), continue; reconnect returns the same chats; a second browser does not see them |
| 3. Member | connect with sign-in, account link signed out and signed in, cancel from the Account page |
| 4. Administrator, on the administrator's test agent | the warning on the consent page of an "Ask" way and of direct use; a reading administrator tool; a harmless critical tool with the Tool guard on (asks) and off (does not ask) |
| 5. Direct calls | guide loaded, long result in parts, same call sent twice, switch off during a call, an app restart by an ordinary release while a card waits |
| 6. Clients | MCP conformance suite, MCP Inspector, Claude Code, `a2a-sdk`, A2A compatibility kit, call-back receiver. **By the user in their own accounts:** claude.ai and ChatGPT |
| 7. Pages | consent, handover, lists, Abilities card, chip: phone width and desktop |

### 7.1 Clients tried on the development app (2026-12-25)

| Client | Way | Seen |
| --- | --- | --- |
| Claude Code (`claude -p`, address and token in an MCP configuration file) | both MCP ways | asks and gets the answer in the call; loads a guide, reads, corrects a refused form, hands the person the link |
| MCP Inspector 2.20.0, command line | tools directly | lists and calls tools |
| MCP conformance suite 0.2.0, versions 2026-07-28 and 2025-11-25 | tools directly | every failed scenario needs a sample tool, prompt or resource of the suite's own test server, which this app does not have. `resources/*` and `prompts/*` answer "Method not found" on purpose |
| `a2a-sdk` 1.4.1 (Python) | A2A | card, send, stream, get, list, the signed-in card |
| A2A test kit (`a2a-tck` at `5e6f37c`), rules marked "must", JSON-RPC | A2A | 51 passed, 12 failed: five need the kit's own sample agent, four send one `messageId` for different messages, which this app refuses; one reports the refused unknown `contextId` that its own text asks for; one stream timed out behind the test's buffering stand-in for sign-in, and streams were seen working with `a2a-sdk`. The last, the error code for a wrong `Content-Type`, was corrected to `-32005` |
| A receiver made for the test | A2A call-backs | refused without the code; then "working" and "completed", signed |
| claude.ai (2026-12-27, added by the user) | tools directly, signed in and as a visitor | connects, loads guides, calls tools, hands over the link; the person answers behind it. It shows a form in its own chat, in its own look, and goes on with the answer (seen by the user, 2026-12-28); it gives up when nobody answers for 124 seconds; the app then shows it once more (`protocols.md` 6.2). With a link it goes on checking by itself. It keeps its own copy of the tool list: an ability switched on later stays unseen until Claude refreshes the list (`protocols.md` 3.2) |
| Gemini (2026-12-28, added by the user) | tools directly, signed in | connected with a client ID made by hand, because the app refused its automatic registration. The app now takes a longer list of return addresses, which is the likely cause; connecting without a typed client ID, a form, and a renewal are not seen yet |
| Freebuff (2026-12-28, added by the user) | tools directly | has only a field for a token and does not open the connect page, so it was refused (401). Fixed tokens ([tokens.md](tokens.md)) are for such apps; not tried with one yet |
| ChatGPT (2026-12-28, Free plan, added by the user) | tools directly, signed in | connects, lists and calls the tools, gets one refusal for every skill it may not see. The link is clickable, also while ChatGPT still works, and opens in the tab of the last link. It goes on checking by itself, so the answer arrives without a message from the person, and the page behind the link closes its own tab. It keeps its own copy of the tool list, also in new chats, and cannot refresh it itself: the person presses "Refresh tools" in the plugin's settings, which then counts for open chats too |

Seen by hand, at phone width: a visitor connects, answers over the link in another browser, writes a message, says "stop"; the same browser comes back as the same visitor and another one cannot; an account link signed out and
signed in; the list under Manage account with Cancel. Also renewing, revoking, one level's switch off, five equal writes at once (one ran). Pressing Approve, entering a credential and "Let NAME continue" are left to the user, as only a person may decide those.

## 10. Questions and their answers

Answered by the user on 2026-12-24, or decided by the planning session and shown to the user without objection ("planning").

1. **Tool guard on for operators of the default agent?** User: **leave it off**. The owner's outside agent in Auto mode is then asked nothing; the consent page says so ([security.md](security.md), S1).
2. **More `ledger_guarded` marks?** Planning: **none for now** (S1). A window that allows all host requests should be opened for one chat, not for everyone, while an outside agent of the owner is connected (S5).
3. **What a visitor connection is for:** planning: **one person's assistant**, with today's visitor limits.
4. **Administrator confirms "it is you" when connecting:** planning: **yes**, password or passkey, once per connection, all three ways. User, 2026-12-26: a sign-in from the last 10 minutes counts, so nobody types the password twice.
5. **A visitor presses a button in a browser every 30 days:** planning: enough for the first version.
6. **Counting direct calls:** planning: calls less than 10 minutes apart are one message, for at most an hour and at most as many calls as one message may take steps (100 on Free, 500 on Plus).
7. **An outside agent that controls the person's own signed-in browser can press Approve:** planning: accepted for the first version (S2).
8. **Credentials through a visitor's link:** user: **yes, with a warning** (S4).
9. **A2A:** user: **build version 1.0 as agreed**; Gemini Enterprise and Copilot Studio when there is a use for one.

## 11. Review record

36 findings of the review, each checked against the code or the product's own documentation. "Fixed" = the plan was wrong and is corrected; "question" = also put to the user.

| # | Finding | Outcome |
| --- | --- | --- |
| 1 | `watch_sessions`: an outside agent writes the text the Tool guard later takes for the person's request | Fixed. Automations carry the mark of the outside agent and end with its connection: 2.2 rows 25-26, R3, section 5 |
| 2 | Runs started by ordinary notices in an ask chat carry no connection | Fixed. Every run a notice starts there is marked and checked: 3.1, R3 |
| 3 | "Ask this agent" shows an administrator no warning, guard statement or confirmation | Fixed for all three ways: section 4, question 4 |
| 4 | A connection gains power when the account is raised later | Fixed. It ends and needs a new Allow: section 1, section 5, A3 |
| 5 | Stop is bypassed with a new chat or label | Fixed. Stop holds the client in all chats and ways: 2.2 row 24, H5b |
| 6 | Closed or answered panels give free model runs without end | Fixed. The continued run shares the steps of the message it belongs to: 3.5 |
| 7 | Waiting visitor asks fill the owner's runs at once, outside guests the 30-day people limit | Fixed. A waiting ask gives its slot back; outside guests take no people place: 2.2 row 12, H1, A6 |
| 8 | One message buys up to 3,600 direct calls | Fixed. A burst also ends at the step limit: 3.2, question 6 |
| 9 | The visitor link can be used to collect a stranger's credential | Fixed with a warning above the field; question 8, risk 10 |
| 10 | A client document may call itself "Claude" without a warning | Fixed. The proven address leads, the sentence is on every page: risk 6, `access-sign-in.md` 3 |
| 11 | A stolen refresh token used within 60 seconds gives a second, unseen chain | Fixed. The other chain is retired and its use ends the connection: A3, risk 13 |
| 12 | Waiting asks hold shared slots; the "runs at once - 1" rule limits a number that no longer exists | Fixed, rule dropped: `account_run_limit` serves test accounts only (`crates/modules/access/src/authority.rs:317`) |
| 13 | No release implements the live check for asks | Fixed. New release R3, rules by kind |
| 14 | `task_view` follows a request back to the same run | Fixed. It follows only a different run: H2 |
| 15 | The run is stamped in a function that never sees it | Fixed. It is stamped where the run is made, in `followup_consume`: H2 |
| 16 | Page requests share the panel slot and would start runs | Fixed. Only the three request panels count: 3.5 |
| 17 | `open_panel` has no transaction argument | Fixed. `open_panel_in`: 3.5 |
| 18 | An answered request is not continued when no messages are left | Fixed. The message count is not checked for it: 3.5 |
| 19 | State `recovery` is covered by no rule | Fixed. "Outcome unknown", kept for repeats, not counted as open: `direct-tools.md` 5, 7, 8 |
| 20 | `outside_messages` is created after its first use | Fixed. Made in H1 |
| 21 | A cancel that lands after the result was saved | Fixed. The saved result wins: `direct-tools.md` 7 |
| 22 | The panel file in a crate that excludes module code | Fixed. Own small crate: 3.5 |
| 23 | No examined ready-made A2A product can connect | Confirmed in both products' documentation. Question 9 |
| 24 | A visitor's chat and guest are deleted after 30 days of daily direct use | Fixed. A direct call counts as use; no guest goes while its connection is open: R5, A6 |
| 25 | `visitor_chats` is in no release | Fixed. Setting dropped, see 26 |
| 26 | Question 3 leaves out the message limit | Fixed. Question 3 rewritten with the numbers |
| 27 | A lost page locks an A2A visitor out for an hour | Fixed. New link 5 minutes after the last was opened: 2.2 row 16, P6 |
| 28 | Claude can answer `decline` by itself | Fixed. `decline` ends nothing: 2.2 row 27, P4 |
| 29 | Missing dependencies in the release table | Fixed. Table and lanes redrawn |
| 30 | `host_admin` runs unasked while an allow-all window is open | Fixed. Risk 11, question 2 |
| 31 | The administrator test cannot use the ordinary account's agent | Fixed. Second test agent: section 7 |
| 32 | An app page ends a waiting request; an old one causes a false "replaced" | Fixed with 16 |
| 33 | "Remove access" cannot be answered on the visitor's page | Fixed. Allowed for the grant the open request names: H3; F1 closes the panel |
| 34 | Agents with only a website widget are closed to outside visitors | Fixed. Stated in 2.3 and on the Abilities card |
| 35 | Result size above Claude Code's limit | Fixed. 45,000; its documentation says 50,000 |
| 36 | The administrator's list is not a decision | Fixed. Dropped, and the owner's list with it: 2.3 |
