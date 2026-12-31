---
status: planned
summary: Security issues of outside-agent access - what the plan covers, what is weak, the stronger method for each, and what must be settled before switching on
covers: crates/modules/outside_agents/src/proof.rs, crates/modules/outside_agents/host/src/consent.rs, crates/modules/outside_agents/host/src/tokens.rs, crates/modules/outside_agents/host/src/links.rs, crates/modules/outside_agents/host/src/handover_page.rs, crates/modules/outside_agents/host/src/visitor.rs, crates/modules/access/src/outside_access.rs, crates/modules/engine/src/runtime/outside.rs
---

# Outside agents: security issues

> **Planned.** Belongs to the [overview](../outside-agents.md). It describes what will be built, not what is live.
> "In force" rules of the app are in [security-spec.md](../security-spec.md); IDs such as TOOL-9 refer to it.

An outside agent is a program the app does not control. It acts with a real person's rights, it can be misled by any text it reads, and its calls arrive from the internet.
This document lists every known issue in three groups: **weak** (the plan is not strong enough by itself), **covered if built exactly** (easy to get wrong), and **accepted for now**.

## 1. How to read an entry

- **Plan** = what the approved plan builds. **Stronger** = a better method that is *not* in the plan. A stronger method is a proposal: it needs the user's agreement before it is built.
- **Weight**: *critical* = someone could change the server or take over an account or its data; *high* = someone acts or sees data without the person knowing; *medium* = cost, blocking, or a limited leak.

## 2. Weak points that need a stronger method

| ID | Issue | Weight |
| --- | --- | --- |
| S1 | Most powerful tools never ask in Auto mode | critical |
| S2 | An approval does not prove that a person gave it | critical |
| S3 | A visitor's link can be opened by the outside agent itself | high |
| S4 | A visitor's link can collect a stranger's credential | high |
| S5 | An administrator's connection reaches the server for 30 days | critical |
| S6 | Text the outside agent reads can steer it (prompt injection) | critical |
| S7 | A stolen connection token works from anywhere | high |
| S8 | Client names and addresses can deceive the person at the consent page | high |
| S9 | Visitors have no reliable address, so limits are shared | medium |
| S10 | One connection for many customers shares everything but the chat | high |
| S11 | Nobody but the person sees which outside agents are connected | medium |

### S1. Most powerful tools never ask in Auto mode

**Issue.** Only tools on the `ledger_guarded` record rung ask in Auto mode, and only while the Tool guard is on for the level. 84 writing tools are not marked, among them `shell`, `file_edit`, `file_write`, `build_work`, `build_edit`, `build_release` and `host_admin` (table in [direct-tools.md](direct-tools.md), section 14).
The Tool guard is off for the Operator level of the default agent, by the user's decision. There an outside agent in Auto mode is asked nothing at all, not even for a source publish.

**Plan.** One rule for in-app and outside agents (C1). The consent page states the mode, whether the guard is on, and warns an administrator.

**Stronger, best first.**
1. Give each level a ceiling that a mode cannot loosen: "no Auto for outside agents", and "always ask" per tool. This is TOOL-9, still a target today, and it is the real answer.
2. Mark the tools that change the server or its code as `ledger_guarded`. This also makes the app's own agents ask, which is why the user left it out for now.
3. Without either: connect outside agents to a **separate agent** that has only the abilities needed and the Tool guard on, never to the default agent as administrator.

### S2. An approval does not prove that a person gave it

**Issue.** An approval is a request from a signed-in browser. An outside agent that can control the person's own browser can press Approve, and the server sees no difference.

**Plan.** The connection's own token can never approve: it is accepted on no app route, and five handlers refuse it as well. The app's own browser and fetching tools refuse the handover address. Control of the person's browser is accepted for the first version.

**Stronger.** Ask for a **passkey with user verification** (fingerprint, face or device PIN) for each approval of a critical call, each credential and each "allow" in a chat that an outside agent drives. The signature must cover the request id, the tool and a digest of its arguments, so it cannot be used for another call.
A password is weaker, because the same browser may fill it in. Depends on validating passkeys first ([passkey-sign-in.md](../roadmap/passkey-sign-in.md)).

### S3. A visitor's link can be opened by the outside agent itself

**Issue.** The link is enough by itself, and it travels through the outside agent. One with a browser can open it and approve its own request. It is also a departure from MCP, which requires checking who opens such a link; the link is therefore sent to visitors only as plain text.

**Plan.** Accepted by the user for visitors only. The link works once, for an hour, for one chat, and gives no sign-in.

**Stronger, best first.**
1. **Same browser**: open the link only in the browser that pressed "Continue as visitor". Its secret cookie `v3_outside` already exists in the plan. Costs little, and stops an agent that uses another browser. A person who changes devices uses method 2.
2. **Code to email or phone** before an approval counts.
3. Let a level require an account for critical tools, so visitors cannot approve those at all.

Until one of these exists, **give the Visitor level no tool whose approval matters**: no payments, no messages to third parties, no deletions.

### S4. A visitor's link can collect a stranger's credential

**Issue.** Someone connects as a visitor, lets the agent ask for "Your OpenAI key" and sends the link to a stranger. The page is real and on the app's own address, and the key then belongs to the sender's connection.

**Plan.** The user allows credentials there, with a warning above the field that says who can use what is typed.

**Stronger.** Same browser as in S3, which stops this attack completely. Otherwise: no credential or Git form on visitor links. The label of a request is chosen by the caller, so it must always be shown as quoted, unproven text and never as the page's heading.

### S5. An administrator's connection reaches the server for 30 days

**Issue.** A fixed token ([tokens.md](tokens.md)) may even last forever: the user decided on 2026-12-28 that administrators get no shorter limit. With direct tool use, the holder of an administrator's connection has source edits, commands, builds and host requests. With a shell, "the outside agent can never approve" is a rule of the app's interface, not a guarantee.
While a window that allows all host requests is open for everyone, `host_admin` changes from an outside agent run at once.

**Plan.** The administrator confirms "it is you" when connecting, or has signed in within the last 10 minutes. Rights are read again at every step. A raised level or new administrator rights end the connection.

**Stronger.**
1. Administrator connections last **hours, not 30 days**, or need a fresh confirmation each day.
2. Host requests that come from outside-agent runs are never covered by an allow-all window (the run's origin mark makes this a small check in the host helper).
3. A separate administrator switch, off even when direct use is on for the level. The user decided against a separate rule for administrator tools, so this needs a new decision.

### S6. Text the outside agent reads can steer it

**Issue.** Web pages, emails, files, tool results and other people's messages can contain instructions. The outside model may follow them with the person's rights, and the app cannot see that it happened. The other direction exists too: the app's tool results enter somebody else's agent.

**Plan.** Limits are the mode, the guard, the level's tools, the speed cap and the action ledger. Text from an outside agent is marked as not coming from a person and never counts as the person's wish, also in automations and watched chats it creates.

**Stronger.**
1. Finish TOOL-13 for every source: mark web, browser and scraper output as untrusted, and require an approval for writing, sending and settings tools **after** such content entered the chat. For direct tool use the app sees every result, so it can enforce this itself.
2. Do not give one connection all three of: private data, untrusted content, and a way to send data out.
3. Show the exact arguments on the approval card, never the caller's description of them.

There is no complete technical protection against this. Plan levels as if the outside agent will be misled at some point.

### S7. A stolen connection token works from anywhere

**Issue.** Tokens are bearer tokens: whoever has one can use it. Refresh tokens live in the client's storage for up to 30 days. A fixed token is copied by hand, does not change, and works until the end its maker chose.

**Plan.** Random tokens stored only as digests, one hour of life, refresh tokens that change at each use, detection when a retired one is used, one agent and one way per token, immediate cancel, end at password change.
Left over: a thief who refreshes within a minute of the real client is noticed only at the client's next refresh, at most about an hour later. Nothing notices a stolen fixed token by itself: the person sees "last used" in the lists, is told when one is made, and can cancel or replace it at once; "cancel if unused" ends forgotten ones.

**Stronger.** Tokens bound to a key that the client holds (DPoP, RFC 9449), offered where a client supports it. Whether Claude or ChatGPT support it was not checked. Until then: notify the person when a connection is used from a new network after a long pause, and keep administrator connections short (S5).

### S8. Client names and addresses can deceive the person

**Issue.** Any program can call itself "Claude". Dynamic registration has no proof of identity at all, and any local program can use a localhost return address.

**Plan.** The page leads with the proven address and shows a picture only for a proven one (read by the server from that address, never by the browser), marks unproven ones with a question mark and a warning, never skips consent, warns about localhost, and says "Continue only if you just started this yourself."

**Stronger.** A short list of known clients (exact document addresses) shown with a "known" mark, and everything else shown as unknown. An agent's owner may limit connections to known clients. Turn off dynamic registration when the clients in use no longer need it.

### S9. Visitors have no reliable address

**Issue.** Public visitors arrive as `0.0.0.0` until Cloudflare adds the proof header ([guest-limits-followups.md](../roadmap/guest-limits-followups.md)), and assistants call from a few shared addresses. Limits per address then count everybody together or not at all. One person can use up an agent's daily number of new outside visitors, delay new connections, and spend the owner's money through many guests (ANON-6, ABUSE-1).

**Plan.** Limits per connection, a daily number of new outside visitors per agent, and an app-wide cap on new sign-ins.

**Stronger.** Add the Cloudflare proof header first. Put a bot check (for example Turnstile) in front of "Continue as visitor". Add a daily cost ceiling per agent for all outside visitors together.

### S10. One connection for many customers shares everything but the chat

**Issue.** Chats of one connection are kept apart, but stored credentials, notes, saved files, tools that read other chats, and all limits are shared. One customer's key could be used in another customer's conversation.

**Plan.** Documented; a visitor connection is meant for one person's assistant.

**Stronger.** Refuse stored credentials on a connection that uses more than one `_conversation` label, or keep a separate vault per conversation. Until then a business needs one connection per customer.

### S11. Nobody but the person sees the connections

**Issue.** The owner of an agent and the administrator cannot list who is connected. They can only switch the way off for everyone, so misuse is found late.

**Plan.** The person has a list with Cancel. Each new connection sends that person a notification and a mail.

**Stronger.** A read-only count and list for the agent's owner (client address, level, last use, calls today) with Cancel, an audit event for each connection made, refused and ended, and an alert when refusals or calls rise sharply.

## 3. Covered, if built exactly as written

Each of these is safe only with the named detail. A reviewer checks each one by hand and the test must exist.

| ID | Danger | What must be exact | Release |
| --- | --- | --- | --- |
| S12 | A new credential kind counts as a full sign-in until it is listed as restricted | listed in `restricted()` and `restricted_document()`; tested against **every** route | A2, H3 |
| S13 | The approval route checks the account, not how it signed in | the five handlers refuse the kind, in addition to the route table | A2 |
| S14 | Automations and watched chats outlive the connection and look like the person's wish | they carry `run.outside`, wait for the person on critical calls, and stop with the connection; so do their reports into the person's own chat | R3, R4 |
| S15 | Rights change between approval and execution | the live check runs again right before the tool, not only at admission | R2, R3 |
| S16 | A retried call runs twice (payment, message) | one stored call per identical request; "outcome unknown" is never retried by itself | R5 |
| S17 | The app visits addresses chosen by strangers (client documents, their icons, call-backs) and could reach private networks | one shared request function: https, public IPv4 addresses only (never IPv6: the server's own network has public IPv6 addresses), address pinned, no redirect, size and time limits, answers never repeated to the caller. As a second barrier, block private networks for the API process at the host, as TOOL-15 does for workspaces | A4, P7 |
| S18 | Call-backs carry the final answer to an outside address | no delivery before the code came back; rights checked again when sending; signing key never sent. **Repeat the code check at least daily**, because a domain can change hands | P7 |
| S19 | A credential leaks through a notice, result, log or call-back | the marker test over every output; the value is never in an outcome text | F1, H2, P4 |
| S20 | The link's token leaks through logs, previews or the address bar | token only after `#`, sent in a request body, removed at once, spent by a button press and not by opening | H3, H4 |
| S21 | The visitor's page credential is readable by scripts on that page | strict content policy, no foreign scripts, all caller text drawn as plain text, one chat, one hour. Any script injection in the chat page breaks this, so chat rendering is part of the review | H4 |
| S22 | Return addresses at sign-in send the code to an attacker | exact match except the port on localhost; S256 always; a code works once and a second use ends the connection | A4, A5 |
| S23 | "Unknown" and "not yours" differ and reveal other people's chats or agents | the same words, status and shape for both | P1 to P6 |
| S24 | A lower level sees tools the designer switched off | the full decision `live_tool_decision` with the level's visibility, never `direct_tool_decision` | R1, R5 |
| S25 | Guidance and instructions are open at levels that allow them (C3) | nobody may put a secret or a private rule into instructions, skills or tool descriptions; a rule that must hold belongs into the tool | all |
| S26 | A restored backup brings back cancelled connections and used links | the restore step (`docs/restore-development.md`) ends all of them | A7, done |
| S27 | Going back to an older release with a switch on makes that level fail to load | switch every way off first ([overview](../outside-agents.md), section 8) | A1 |

## 4. Accepted for now

Accepted by the user or shown to the user without objection on 2026-12-24. Each is copied into section 6 of `docs/security-spec.md` by the release that makes it real.

- A visitor's outside agent may approve its own request (S3), and visitors may enter credentials after a warning (S4). *User.*
- The Tool guard stays off for operators of the default agent, and no further tools are marked critical (S1). *User; marks: planning.*
- Every tool of a level is open to its outside agents, administrator tools and tools that read the person's other chats included (S5). *User.*
- Control of the person's own browser defeats approvals (S2). *Planning.*
- The remaining smaller risks are in section 9 of the [overview](../outside-agents.md).

## 5. Before the app-wide switch is turned on

| # | Must be true | Issues |
| --- | --- | --- |
| 1 | Every row of section 3 has its passing test and a second person's or agent's review | S12 to S27 |
| 2 | The user has decided, with this document at hand, about S1, S2, S3 and S5 | S1, S2, S3, S5 |
| 3 | The first outside agents connect to a separate agent with few abilities and the Tool guard on, not to the default agent as administrator | S1, S5, S6 |
| 4 | The Visitor level of every agent with a way switched on has been read tool by tool | S3, S4, S24 |
| 5 | Real visitor addresses reach the app, or no agent is open to outside visitors | S9 |
| 6 | An attack test by someone who did not build it: approve my own request, reach another chat, keep access after Cancel, reach a private address, use a link twice | all |
| 7 | Switching off was tried on the running app: all requests refused, streams closed, waiting work stopped | all |
| 8 | The build broker records which run caused a build, or the user accepts the gap. The build broker's board messages don't say which run caused the build. When an outside agent works in one of the person's own chats and starts a build there, a later board message about it starts an ordinary run of the person, outside the connection. In the outside agent's own chats this can't happen. | S14 |

**Order of the stronger methods, by effect for the effort:** same browser for visitor links (S3, S4) · short administrator connections and no allow-all window for outside runs (S5) · real visitor addresses and a bot check (S9) · owner's list and audit events (S11) · level ceilings, TOOL-9 (S1) · approval after untrusted content, TOOL-13 (S6) · passkey per approval (S2) · key-bound tokens (S7).
