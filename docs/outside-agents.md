---
status: current
summary: Outside agents use a WebAgent agent over MCP and A2A - overview, decisions, risks
covers: crates/modules/outside_agents/host/src/lib.rs, crates/modules/outside_agents/host/src/service.rs, crates/modules/access/src/outside_access.rs, config/access/policy.json
---

# Build plan: outside agents use a WebAgent agent (MCP and A2A)

Approved by the user on 2026-12-24 for building in small releases. **All parts are live. The switch for the whole app is off until the user turns it on**, except while a test runs. Each release marked its row in the [release list](outside-agents/releases.md) when it was done.
Clients that work: [releases.md](outside-agents/releases.md), section 7.1. Statements about the app were checked by reading source at `9deb54c68` and `30a753214`, not by running it.

| Document | Holds |
| --- | --- |
| [security.md](outside-agents/security.md) | **Read first.** Every known security issue, how the plan handles it, the stronger method where that is not enough, and what must be settled before switching on |
| [access.md](outside-agents/access.md) | connections: the check on every request, visitors, switches per level, limits, cancel |
| [access-sign-in.md](outside-agents/access-sign-in.md), [access-data.md](outside-agents/access-data.md) | addresses and answers of the sign-in, client identity, connect page; tables, state changes, rules and tests |
| [tokens.md](outside-agents/tokens.md) | fixed tokens for apps without a sign-in, and the lists of connections |
| [direct-tools.md](outside-agents/direct-tools.md) | running the agent's tools for an outside caller, with the table of every writing tool |
| [handover.md](outside-agents/handover.md) | requests to the person and how the work goes on |
| [handover-page.md](outside-agents/handover-page.md), [handover-cases.md](outside-agents/handover-cases.md) | the page behind the link, typed messages and Stop; special situations |
| [protocols.md](outside-agents/protocols.md) | the MCP endpoints |
| [waiting.md](outside-agents/waiting.md) | what a client gets while the person must act: form, link, text or task |
| [a2a.md](outside-agents/a2a.md) | the A2A endpoint and its call-backs |
| [protocols-build.md](outside-agents/protocols-build.md) | limits, code, tables and tests of the endpoints |
| [interfaces.md](outside-agents/interfaces.md) | shared names, settings, tables and addresses |
| [releases.md](outside-agents/releases.md) | releases, clients that work, questions and answers |

Where they differ, this overview wins over the other pages. Folders: `ENG` = `crates/modules/engine/src`, `CHAT` = `crates/modules/chat/host`.

## 1. What gets built

**First, a fix for the app itself.** Today, after you save a credential, the card says "Tell the agent to continue" and nothing happens until you write. After the first release, saving or refusing a credential, Git access, website access, a form or a
help request finishes the waiting action like a background task: the agent is told the outcome and carries on by itself, in every chat.

**Then, three ways for an outside agent** (Claude, ChatGPT, a client's own agent) to use one of your agents. Each is a switch per capability level on the agent's Connections and sharing page, all off at first:

1. **Ask this agent (MCP)**: it sends messages, your agent does the thinking and answers.
2. **Ask this agent (A2A)**: the same, for software that speaks A2A, with call-backs.
3. **Use this agent's tools directly (MCP)**: the outside agent does the thinking and runs the tools the level has, with their guidance. The app's own model is not used.

The person connects once in the browser: signs in (or presses "Continue as visitor"), sees what is allowed, presses Allow. A connection lasts 30 days and can be cancelled at any time. For an app that only takes a token, a signed-in person makes one and chooses how long it works ([tokens.md](outside-agents/tokens.md)). It also ends when the person's rights on that agent are raised, so more power always needs a new Allow. Each visitor connection is one guest, whatever addresses the outside agent
calls from, and the same browser gets the same guest back after a reconnect.

**When a person is needed**, the outside agent gets a link to hand over. It opens a small page with the approval, credential or form ready, and from there the whole chat. A form or choice is shown inside the outside agent itself where it can do that. The person can read, answer, type and stop; Stop ends this outside agent's open work for that person with this agent, in all its chats, and refuses new work from it until the person lets it continue. The link works once, for an hour. A member's or operator's link asks for their own
sign-in; a visitor's link is enough by itself. The outside agent can never approve through its connection, and never sees a credential.

**What asks you first** is the app's one existing rule: the execution mode, plus tools on the `ledger_guarded` record rung in their `tool.json` while the Tool guard (Abilities page, Tool settings and runtime card) is on for the level.
**Stated plainly: the Tool guard is off today for the Operator level of the default agent. Your own outside agent in Auto mode would be asked nothing, not even for a source publish** (question 1).

Chats of outside agents are in your normal chat list with the agent's name on them. Use counts against the same allowance as the person's own chats, with a speed cap on top.

## 2. Decisions

### 2.1 Agreed with the user

| Topic | Decision |
| --- | --- |
| Ways in | A2A to the agent, MCP to the agent, MCP to its tools; one switch each per capability level, all off at first. MCP and A2A only, no protocol of our own |
| Direct tool use | opens every tool the level has, administrator tools included for administrators; no switch per ability or tool |
| Approvals | the agent's execution mode decides; critical tools as in C1 |
| Link of a visitor | the link alone is enough. A credential may be entered there, with a warning above the field |
| Link of a member or operator | that person's own sign-in; the connection itself can never approve |
| Link life | one hour, one use; a new one can be asked for while the request waits |
| Page behind the link | only what waits, in the look of the connect page, and a link to the full chat, where the person can read, type and stop |
| Connection | 30 days, then reconnect; the person can cancel it at any time |
| Fixed token (2026-12-28) | for apps that only take a token: 1 hour to forever as the person chooses, with "cancel if unused"; signed-in accounts only; no special limit for administrators |
| Call-back address (A2A) | must return a code first; private networks blocked; the final answer is included |
| Discovery | public only when the agent allows visitors, otherwise after sign-in |
| Limits | the person's own allowance and payer, plus a cap on calls per minute |
| Chats | in the normal list, labelled with the outside agent's name |

Corrections by the user (they win over everything else):

- **C1. Critical tools** are the ones on the `ledger_guarded` record rung in their `tool.json`, governed by the Tool guard switch (Abilities page, Tool settings and runtime card) of the caller's level. Guard on: a critical call from outside always waits for the person. Guard off: it follows the mode like any other tool. No second list for outside agents.
- **C2. A credential or other request to the person finishes like a background task**: saving or refusing it completes the waiting action and the agent carries on by itself, in the app's own chats too.
- **C3. Tools and their guidance are open** to whoever the level allows. A tool is left out only when it cannot work outside the app. The agent's own instructions are not sent unasked.
- **C4. One anonymous user per outside-agent connection**, whatever addresses it calls from. Never one for everybody who uses the same product.

### 2.2 Contradictions between the designs, settled

| # | Point | Settled | Why |
| --- | --- | --- | --- |
| 1 | When a critical tool asks | `guard_mode` and `apply_guard` as they are (`ENG/runtime/critical_guard.rs:74, 102`). An outside call never counts as asked for by the person, and no model judges it. Guard off or "record": the mode decides, the call is recorded | C1 |
| 2 | Exempting `request_credential` and `request_site`, which were critical | No exemption for `request_site` (`ledger_guarded`): with the guard on the person approves and then answers, on the same open page. `request_credential` moved to the `ledger` rung (task widget-r1): no approval | one rule |
| 3 | Tools left out | Nine that cannot work outside: `background_calls_read`, `background_calls_cancel`, `recall_compacted`, `context_assets`, `set_app_view`, `remember_automation_state`, `prebuild_audit_task_view`, `prebuild_audit_verdict`, `prebuild_audit_dispute_result`. Reasons: `direct-tools.md` 11 | C3 |
| 4 | Guidance | The ordinary `load_skill` and `list_skills`. `load_skill` returns the full text to an outside run; today it may answer only "already supplied" | C3 |
| 5 | Switching to Auto from outside | Needs nothing new: the engine always asks for it (`ENG/runtime/run.rs:2724`) | read in code |
| 6 | Scripts as a way round an approval | Needs nothing new: a script step is a reading tool or `browser_input`, never a critical tool (`crates/modules/abilities/src/scripts.rs:94`). A test keeps it so | read in code |
| 7 | What follows an answered panel | One completion path for all chats, built first (F1). Ask chats: the agent runs on. Direct calls: the waiting call ends with the outcome. The run that goes on belongs to the message that was already counted, also when no messages are left (3.5) | C2 |
| 8 | Second panel while one waits | A second request to the person replaces the first, everywhere; the first ends as "replaced" and is reported. No refusal, no queue. A page request (`set_app_view`) or the handover card of `delegate_to_agent` is no request to the person: it never replaces one and never causes a notice | same rule in every chat |
| 9 | Which id the outside agent gets | The ask id or the direct call's run id. The id in `person_requests` stays inside. One `check_request`, built by the protocols part | a caller told "still running" has no other id |
| 10 | Names of the ways | `a2a`, `mcp_agent`, `mcp_tools` | one spelling |
| 11 | Place of the settings | Section `outside_agents` in `config/access/policy.json`; no new file | an older release keeps an unknown section (test `saved_policy_extensions_survive_validation`) |
| 12 | Waiting asks hold a run slot | They give it back while they wait for the person, and take it again when the answer arrives. The chat itself stays blocked by its unfinished run. No separate limit on open asks: the person's runs at once, the agent's people at once and the owner's total apply as to any chat | a waiting ask would otherwise block the owner's other members and visitors for up to 24 hours (`requester_quota.rs`, owner total: 2 on Free) |
| 13 | Speed cap | Counted once, by `admit_call`, 60 a minute. `check_request` counts only as a request | was counted twice, 30 and 60 |
| 14 | MCP before 2026-07-28 | Plain text with the link; no error -32042 | the endpoint is stateless and cannot know what the client declared |
| 15 | MCP task without URL elicitation, or a visitor | The task completes with the text and link. Visitors never get URL elicitation; a form or choice is shown inside the outside agent to everyone, as it holds no link (user, 2026-12-27) | that form forbids links that already carry access |
| 16 | Links per request | 24. Over A2A a read makes a new link when the last one ran out, or was opened at least 5 minutes ago while the request still waits | A2A clients poll for up to a day and cannot ask for a new link |
| 17 | Message to a busy chat | Refused as "busy", never queued | it could slip into the person's own run |
| 18 | Whose chats | Chats, asks and calls belong to the **line** (3.1), rights to the connection | C4 |
| 19 | Proof of a returning visitor | A new secret cookie `v3_outside`, not `v3_browser` | the `v3_browser` id is kept in the guest log's details, and a website widget can send its own (`src/api/embed.rs:1129`) |
| 20 | Counting new outside guests | Outcome `admitted_outside`, own cap per agent and day | existing caps count only `admitted` (`crates/modules/accounts/src/guest_log.rs:119, 139, 163`) |
| 21 | Same direct call sent twice | "Same" includes the chat; the optional `_conversation` label picks the chat | two customers of one business must not share a result |
| 22 | Saved approvals ("Remember") | Do not count for outside runs and are not offered | the present rule for runs another agent's message started (`ENG/runtime/policy.rs` ~294) |
| 23 | Website access | The outcome is a background notice, no longer a message in the person's name | C2; one path |
| 24 | How far Stop reaches | All ways and chats of that client, for this person and agent, until "Let NAME continue" | a caller could otherwise go on in a new chat a second later |
| 25 | Work that starts later: automations, watched chats, notices | Carries the mark of the outside agent that caused it (`run.outside`, kind `child`): critical calls are never taken as the person's wish, and the work ends with the connection | `watch_sessions` is not critical and may run for 30 days; the guard's model would read its stored text as the person's task (`crates/modules/actions/host-storage/src/storage.rs:343-362`) |
| 26 | A connection whose 30 days are over, and one that was cancelled | Later work goes on under a renewed connection of the same line. After a cancel it does not | the person proved again who they are; a cancel is a "no" |
| 27 | `decline` from an MCP client | Like `cancel`: the request stays open. Only `cancel_request`, `tasks/cancel` or the person in the app ends it | Claude answers `decline` by itself when it cannot show the request |

### 2.3 Provisional, by the planning session

- Every plan may use the feature. A lower level may have a way that a higher one lacks. App-specific return addresses (`something://`) are refused in the first version.
- **A2A is served in version 1.0 only, and the app gives out no client ID and secret.** A fixed token is not a client ID and secret. Gemini Enterprise speaks 0.3 and asks for a client ID and secret; Copilot Studio asks for both and documents the 0.3 method name. Neither can connect (question 9).
- **Visitors can connect only to an agent that its shared app link opens to them** (Members and access: Visitors chosen and Share a WebAgent link on; the app's own agent needs no link). An agent that takes visitors only through its website widget does not qualify. The Connections card on Connections and sharing names the setting.
- **Short names (user, 2026-12-26, random since 2027-01-01).** Every agent has a unique short name in its links: its name and a random ending (`basil-ember-k3x9pd`), so nobody can guess a link. The app makes it; nobody types one. Another name makes another short name: the links with the old one lead nowhere at once and their connections end, so the app asks before a rename. A short name an agent once had is never given to another agent, and there is no limit to how many it has had. The app's own agent keeps the app's name. The short names from before got their ending with that release. The addresses with the agent's id and the separate address for tools are gone.
- **One common address (user, 2026-12-30).** `/mcp` is the app's own agent, the same as its `/agent/{short name}/mcp`: the general address for everyone, with the person's own account in reach ([account-ability.md](account-ability.md)). Every other agent has only its own address. Until then the person picked an agent on the connect page; that search and the switch **Can be found by name** are gone.
- **All links of an agent start with `/agent/{short name}` (user, 2026-12-30)**: its chat, a conversation (`/chat/{id}`), its settings pages, `/mcp` and `/a2a`. The addresses under `/a/` ended with that release, and their connections with them.
- **Ask or tools is chosen on the page (user, 2026-12-26)**, not by the address, and only when both MCP ways are open to that person; **Ask this agent** is preselected. The choice is part of the connection. A2A has its own address and no common one.
- **Who sees connections (user, 2026-12-28).** The person sees and cancels their own. Whoever manages an agent sees everybody's connections with that agent on its Connections and sharing page and can cancel each ([tokens.md](outside-agents/tokens.md), section 4). There is no list of the whole app.

## 4. The parts

- **Requests to the person (F1).** Section 3.5. No design file.
- **Access.** Sign-in, consent page, connections, visitors, switches, lists: `access.md`, `access-sign-in.md` and `access-data.md`, 1-10. A run's rights are read live at each step, so ending a connection or switching off works at once. For all three ways the consent page states whether the Tool guard is on, and warns an administrator: by asking the agent, a caller reaches the same tools as by calling them.
  A new visitor's browser gets the `v3_outside` cookie (32 random bytes, HttpOnly, Secure, SameSite=Strict, only its digest stored). Later the page offers "Continue as the visitor you were". Another browser is another guest: **there is never one guest for all users of a product.**
- **Run.** Direct calls: `direct-tools.md` 4-13. Each call is one short run that starts at the tool step and can never reach a model, with three barriers in the engine. An ask and the work it causes are ordinary model runs, with the ordinary checks plus the live check of their connection. Approvals, ledger, repeat guard, recovery and limits are the app's own. Section 14 there lists every
  administrator and writing tool with what it does in Auto.
- **Handover.** Stored requests, links, page, label, typed messages, stop and continue: `handover.md` 3-12.
- **Protocols.** The three endpoints, waiting for the person, call-backs: `protocols.md` 1-13. Hand-written, no new library.

**A business that serves many people over one connection** is one person or one guest here, with a separate chat per conversation. The app keeps apart the chat history, attached files, approvals and what a link shows. The business must keep apart itself: which chat id,
label, request id and link belongs to which customer. Shared by the whole connection: **stored credentials**, notes, saved files, tools that read other chats, and all limits. Where customers enter their own credentials, it needs one connection per customer.
Stop, pressed by any one of them on the handover page, holds the whole connection. A visitor connection is therefore meant for **one person's assistant**; a business signs in with an account, or makes one connection per customer (question 3).
`docs/outside-agents.md` says this (`protocols.md` 5.3).

## 5. Security rules and how each is proven

Each is a test in the build unless stated. Full lists: `access-data.md` 12.1, `direct-tools.md` 13, `handover.md` 11, `protocols.md` 12.

| Rule | Proof |
| --- | --- |
| The connection opens nothing else in the app | its credential kind against every route row: refused everywhere but at the address it was made at |
| It can never approve or enter a credential, and it answers a form only with what its person filled in inside it, marked as such (`protocols.md` 6.2) | the handlers refuse the kind; such an answer is not the person's own request for the Tool guard; after `check_request`, elicitation "accept", a task update and a chat message saying "approved", the row still waits and the tool did not run |
| Critical tools follow the one rule | every tool with `record` `ledger_guarded`: guard enforcing gives a card in Ask, Auto and custom modes, single and parallel; guard off or record follows the mode, is recorded, 0 model calls. The same for a watch made with `watch_sessions` from an ask chat and from a chat the ask opened |
| A direct call never uses the app's model | the test provider counts 0 calls over success, refusal, card, restart and cancel; reading a model key for such a run is an error |
| Rights are live | switch off each of app switch, level switch, connection, account, membership, ability, tool: before start, while a card waits, between approval and execution, for each kind (`ask`, `call`, `child`) and way. Nothing runs; streams close within 3 s |
| Work caused earlier ends with the connection | an automation, a watched chat, and one notice of each source in an ask chat, with the connection cancelled first: no run starts. With the 30 days over: no run until the person connected again |
| More power needs a new Allow | a member made Operator or administrator: the next call gets 401, and the consent page shows the new level and the warning |
| Stop is not passed by a new chat | after Stop: a call without a chat id, with a new label, over another way and in another chat are all refused until "Let NAME continue" |
| Waiting costs others nothing | an owner's total of 2 and two visitor asks waiting for approval: a member's message still starts; the approved ask takes its place in line again; no second run starts in the waiting chat |
| One message buys one message's work | call number (step limit + 1) of a burst starts a new counted message; ask, close, ask again stops at one message's steps; a guest with no messages left who saves a credential still sees the agent go on |
| Strangers never meet | two guests of the same product, two accounts, two clients of one account: every read answers "unknown", in the same words as for a made-up id |
| One guest per connection | three addresses, one guest; a reconnect with the cookie returns the same guest and chats; another browser, client, agent or a forged line does not |
| Conversations of one connection stay apart | the same call under two labels gives two runs in two chats; a link never shows the other chat |
| A secret stays inside | a marker credential, saved during an in-app chat, an ask and a direct call, appears in no notice, result, stream, call-back, log or event |
| Links are single use and not logged | 20 parallel tries give one opening; the token is gone from the address bar; marker search over logs and the raw `app.db` |
| A person's link shows nothing without sign-in | `inspect` and `open` for an account link return no name, need or chat text |
| A visitor link says where a secret goes | the credential and Git forms on that page show the sentence of `handover.md` 6.2 above the field, at both widths |
| Nothing runs twice | 20 identical calls at once give 1 run; a crash between each pair of steps; a lost answer sent again |
| Call-backs reach no private network or stranger | private, mapped and mixed addresses, redirects, a name that changes its address; no delivery before the code came back |
| Guidance is what the level allows | the list equals the in-app list minus the nine named tools; `load_skill` refused for an ability that is off; the agent's instructions appear only through a tool the level has |
| A lost phone or changed password ends access | a changed account generation ends every connection at its next use |
| A stolen refresh token shows itself | two refreshes within 60 s, then both chains refreshed: the connection ends as `token_reuse` |

`docs/security-spec.md` gets the new rules and the accepted risks of section 9, in the releases that make them true.

## 8. Switching everything off

- **App-wide:** `outside_agents.enabled` = false (All Settings). New requests are refused, streams close within 3 seconds, runs stop at their next step, automations it made start nothing, links and handover pages stop, call-backs wait. No release or restart. Switching on again resumes; nobody reconnects.
- **One level:** its switch on the Connections and sharing page. **One connection:** Cancel in the list, for good; the automations it made are paused with that reason. **For now:** Stop in one of its chats, until "Let NAME continue"; automations it made earlier go on, they end with Cancel.
- A tool already running at that moment finishes, as with every access change today. Chats stay, and their owner can read them.
- F1 is a fix of the app and stays on.
- **Before going back to a release older than A1:** switch every way off on every agent first.

## 9. Accepted risks

1. A visitor's outside agent with a browser can open its own link and approve (accepted by the user).
2. An outside agent that controls the person's **own signed-in browser** can press Approve. The app cannot tell it from the person (question 7).
3. With the Tool guard off, nothing asks in Auto mode. Tools such as `shell`, `python`, `build_work` and `build_release` are not marked critical, so they run unasked in Auto even with the guard on (questions 1 and 2).
4. Injected text can mislead the outside agent's model; the app cannot see that. The mode, the guard, the level's tools and the ledger are what limits it.
5. Direct tool use lets the outside agent read the person's other chats and notes through ordinary tools. The consent page says so.
6. Every client chooses its own name. The page therefore shows the proven address of a client document in its title, says so when even the address is unproven, and always says "Continue only if you just started this yourself."
7. Someone can use up the app-wide limit for new sign-ins and delay **new** connections by a minute at a time. Existing ones are not affected.
8. Outside guests have no address limit, only the cap per agent and day. One person can use up an agent's daily number of new outside visitors, and each of those guests has its own message allowance, which the agent's owner pays. They do not take run slots while they wait, nor people places of members.
9. Someone else at the same browser can continue as the earlier visitor, as with an app guest today.
10. **A visitor link can be sent to somebody else.** An outside agent could ask for "Your OpenAI key" and pass the link to a stranger, who types the key on a real page of this app; it then belongs to the sender's visitor connection. The page says so above the field (question 8).
11. A `host_admin` change waits for an administrator **except while an allow-all window is open** that covers the chat; a window for everyone covers outside agents too (`build-service/host_helper.py:326, 1849`; question 2).
12. Any one customer of a business can hold its whole visitor connection by pressing Stop.
13. Whoever steals a refresh token and uses it within a minute of the real client has access until the real client next refreshes, at most about an hour; then the connection ends.
14. A repeated ask without a chat id starts a second chat. Critical and duplicate-protected tools are still held by the action ledger.

**Unknown until tried:** how claude.ai shows a form (6.2 of `protocols.md`) in plans other than the one tried; how Claude and ChatGPT react to a paused connection (403) and a rate limit (429); whether Cloudflare passes vendor servers and long waits; whether a client that starts several programs at once refreshes from each and so ends its own connection (risk 13's rule). P2 and P8 answer these.

## Where the other sections are

The section numbers did not change when this page was split.

| Sections | Page |
| --- | --- |
| 3 (names, settings, tables, addresses, interfaces) | [interfaces.md](outside-agents/interfaces.md) |
| 6, 7, 10, 11 (releases, live tests and clients that work, questions, review record) | [releases.md](outside-agents/releases.md) |
