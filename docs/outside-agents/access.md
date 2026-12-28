---
status: planned
summary: Sign-in, connections, visitors, per-level switches (outside agents, part of the plan)
covers: crates/modules/outside_agents/src/address.rs, crates/modules/outside_agents/host/src/find.rs, crates/modules/outside_agents/host/src/icon.rs, crates/modules/outside_agents/host/src/card.rs, crates/modules/storage/src/agent_short_names.rs, web/pages/agent/identity/short-name.js, crates/modules/outside_agents/src/client.rs, crates/modules/outside_agents/src/connection.rs, crates/modules/outside_agents/src/request.rs, crates/modules/outside_agents/host/src/clients.rs, crates/modules/outside_agents/host/src/connections.rs, crates/modules/outside_agents/host/src/consent.rs, crates/modules/outside_agents/host/src/routes.rs, crates/modules/outside_agents/host/src/tokens.rs, crates/modules/outside_agents/host/src/visitor.rs, crates/modules/access/src/outside_access.rs, web/connect/*, web/pages/agent/abilities/outside-access.js
---

# Design, part ACCESS: signing in, connections, visitors, the credential kind and the switches

> **Planned.** Nothing here is live until its release is marked done in the [overview](../outside-agents.md), which wins where the two differ.
> Read [security.md](security.md) before changing or building any part of this.

C1 to C4 are the user's corrections, listed in section 2.1 of the overview.

Checked read-only against server source `9deb54c6` on 2026-12-24. Paths are relative to `/home/ar/webagent-dev3/code`.
Nothing here is built. "P" = provisional choice; its alternative is given in one line. Short names used below:

- **way**: one of the three ways in: `a2a` (A2A to the agent), `mcp_agent` (MCP, ask the agent), `mcp_tools` (MCP, act as the agent).
- **connection**: one saved record "this person (or guest) let this client use this agent through this way until this date".
- **line**: what stays the same when a connection is renewed: the same person or guest, agent, way and client. Chats, asks and tasks belong to the line, rights to the connection.
- **consent page**: the page `/oauth/authorize` where a person allows or refuses a connection.
- **app-wide switch**: `outside_agents.enabled` in `config/access/policy.json`.
- **level switch**: one of the three saved switches of a capability level.

## 1. Behaviour from start to finish

### 1.1 A signed-in person connects Claude or ChatGPT

1. The person copies an address from the agent (section 8) and adds it in Claude or ChatGPT.
2. The client calls the address without a token. Answer: HTTP 401 with
   `WWW-Authenticate: Bearer resource_metadata="<origin>/.well-known/oauth-protected-resource/<path of the address>", scope="agent"`.
3. The client reads that document, then `/.well-known/oauth-authorization-server`, identifies itself (client document or
   registration), and opens `/oauth/authorize?...` in the person's browser.
4. The consent page reads its own query and asks the server for a preview. Signed out: the sign-in form is on the
   page itself. An address without an agent (`/mcp`) first has the person choose one. Signed in: the page shows who is asking, for which agent, what it may do and until when.
5. **Allow** creates a one-minute code and sends the browser to the client's return address. **Cancel** sends it back with `access_denied`.
6. The client exchanges the code for a one-hour access token and a refresh token. **The connection exists from this moment.** The person
   gets an entry on the Notifications page and, with a confirmed address, a fixed-text mail.
7. Every call is checked again (section 5). After 30 days the connection ends whatever the client does, and it signs in again at step 2. A connection made with a fixed token skips steps 1-6 and ends when its maker chose ([tokens.md](tokens.md)).

### 1.2 A visitor connects

Same steps 1-3. A signed-out person sees the sign-in form and, only when this agent admits visitors for this way, **Continue as visitor**.
That button creates one guest in the person's own browser request, then continues at step 5. The browser gets no sign-in cookie for that guest, only the return cookie of section 7.
When this browser already connected the same client to this agent as a visitor, the page offers **Continue as the visitor you were** first and **Start as a new visitor** second.

### 1.3 How each vendor starts sign-in on an agent that also allows visitors

**Every address answers 401 without a token, visitors included.** Visitors get their token from the same page, so there is no "anonymous
first, sign in later" state. This matters because Claude starts sign-in only on HTTP 401 with `WWW-Authenticate`, and ChatGPT starts it
from the same 401 plus metadata. (P alternative: no-sign-in visitors. Then neither client would offer sign-in to members, all visitors
behind a vendor share its addresses, and each call would need another way to be told apart from other visitors.)

- **Claude** (web, desktop, phone): returns to `https://claude.ai/api/mcp/auth_callback`. Chooses client documents only when our metadata has
  `client_id_metadata_document_supported: true` **and** `none` in `token_endpoint_auth_methods_supported`; otherwise it registers.
- **Claude Code**: returns to `http://localhost:<any port>/callback` or `127.0.0.1`; the port is ignored when comparing.
- **ChatGPT**: client document `https://chatgpt.com/oauth/client.json`. It prefers `private_key_jwt` but also lists `none`; we must read
  `token_endpoint_auth_methods_supported`, not only `token_endpoint_auth_method`. Its shared return address needs the `iss` answer parameter.
- ChatGPT also reads `securitySchemes` on tools. With 401 on every request that is not needed; the protocols part may add it.

## 2. Addresses and answers

`<origin>` comes only from `V3_PUBLIC_ORIGIN` (https), with the rule of `webagent_push::public_origin` (`crates/modules/notifications/push/src/lib.rs:22`);
never `pages::public_origin()`, which has a built-in default. No origin: the whole feature is unavailable.
Agent ids are already safe path parts (`valid_agent_id`, `crates/modules/access/src/lib.rs:423`).

| Address | Who may call | Purpose |
| --- | --- | --- |
| `/mcp`, `/a/{short name}/mcp` | connection of way `mcp_agent` or `mcp_tools` | handler: protocols part |
| `/a/{short name}/a2a` | way `a2a` | handler: protocols part |
| `GET /.well-known/oauth-protected-resource/{*path}` | anyone | resource document |
| `GET /.well-known/oauth-authorization-server` | anyone | sign-in server document |
| `GET /oauth/authorize` | anyone | the static consent page |
| `POST /oauth/token`, `/oauth/revoke`, `/oauth/register` | anyone; each proves itself | below |
| `POST /api/v3/oauth/consent/preview` | anyone, sign-in optional | what the page shows |
| `POST /api/v3/oauth/consent/agents` | anyone, sign-in optional | the agents to choose from at `/mcp` |
| `POST /api/v3/oauth/consent/icon` | anyone | the picture of the app that asks |
| `POST /api/v3/oauth/consent/visitor` | anyone, same-origin | Continue as visitor, the earlier one or a new one |
| `POST /api/v3/oauth/consent/approve` | a person's sign-in | Allow |
| `GET /api/v3/outside-connections`, `DELETE .../{id}` | a person's sign-in | own list, cancel |
| `/api/v3/outside-tokens...`, `/api/v3/outside-agents/agents/{agent}/connections...` | a person's sign-in | fixed tokens, the list of one agent: [tokens.md](tokens.md) |

**Resource document** (identical in form for any well-formed short name; no database read, so it reveals neither existence nor name):
```json
{"resource":"<origin>/a/<short name>/mcp","authorization_servers":["<origin>"],"scopes_supported":["agent"],"bearer_methods_supported":["header"]}
```
Other paths: 404 `{"error":"Not found"}`.

**While the app-wide switch is off**: both documents, `register` and `preview` answer 404 or a plain "not available here" on the page; `token` answers 503; every address of a way answers 404, with or without a token.
Cancel, revoke and the person's list keep working.

**Sign-in server document**
```json
{"issuer":"<origin>","authorization_endpoint":"<origin>/oauth/authorize","token_endpoint":"<origin>/oauth/token",
 "registration_endpoint":"<origin>/oauth/register","revocation_endpoint":"<origin>/oauth/revoke",
 "response_types_supported":["code"],"response_modes_supported":["query"],"grant_types_supported":["authorization_code","refresh_token"],
 "code_challenge_methods_supported":["S256"],"token_endpoint_auth_methods_supported":["none"],
 "revocation_endpoint_auth_methods_supported":["none"],"client_id_metadata_document_supported":true,
 "authorization_response_iss_parameter_supported":true,"scopes_supported":["agent","offline_access"]}
```
`offline_access` appears only here, never in the 401 or resource document (MCP rule). One scope, `agent`; the agent comes from `resource` or, at `/mcp`, from the person, and so does the choice between the two MCP ways.

### 2.1 Authorize request (read by the page, checked by preview)

Needed: `response_type=code`, `client_id`, `redirect_uri`, `code_challenge` (43 characters), `code_challenge_method=S256`, `resource`. Optional: `state`
(≤ 2 KB, returned unchanged), `scope` (unknown values ignored). A repeated parameter is refused. `resource` must equal one of our three
address forms (`/mcp`, `/a/{short name}/mcp`, `/a/{short name}/a2a`) exactly; only scheme and host compare without case.

`POST preview` body `{"query":"<raw query>","agent":"<short name>","way":"mcp_agent|mcp_tools"}`; `agent` (used at `/mcp` only) and `way` are optional. Answer 200:
```json
{"state":"choose|sign_in|ready","common":true,"request":"<sealed>","client":{"name":"Claude","host":"claude.ai","return_host":"claude.ai","loopback":false,"checked":true},
 "agent":{"name":"…","short_name":"…","description":"…","avatar_color":"…","avatar_image":"…"},"way":"mcp_agent","ways":["mcp_agent","mcp_tools"],"account":{"username":"…"},"level":"Member","administrator":false,
 "guard_on":true,"ends_at":1766600000,"deny_url":"…error=access_denied&state=…&iss=…"}
```
- `choose`: the address names no agent and none is chosen yet; only `client`, `common`, `deny_url` and, signed in, `account` are given. `ways`: the MCP ways open to this person; the page offers the choice when there are two and asks again with the chosen one, which gives a new `request`. A `way` that is not open is not given.
- Signed out: `account`, `level` and `agent` are absent. Where visitors may connect, the answer also has `visitor: true`, the agent, `guard_on`, `ends_at`, a `request` without a user and, with a valid return cookie, `earlier_visitors: [{line, last_used_at}]` (the last 5 used); everywhere else it is the same as for an unknown agent. P3 adds the number of tools. A guest's browser cookie counts as signed out.
- `guard_on`: whether the level's Tool guard is on and the agent's guard mode enforces. `earlier_visitors`: only with a valid return cookie (section 7).
- `checked` = client document (its host is proven); false = self-registered (name and host are only claims).
- A bad client, return address or resource is **shown on the page and never redirected to**: 400 `{"error":"…"}`. Other faults
  (`invalid_request`, `unsupported_response_type`, missing PKCE) carry `deny_url` with that error code.
- No access, or level switch off: 403 `{"error":"Your access to this agent does not include outside agents through this way. Ask the agent's owner to switch it on."}`
  An unknown agent gives the same sentence.

`POST agents` body `{"search":"…"}`, answer `{"agents":[{name, short_name, description, avatar_color, avatar_image, yours}]}`, at most 8 (`crates/modules/outside_agents/host/src/find.rs`). Each is checked with the live rules, so only agents with an open MCP way appear. Signed in: the person's own agents, also without a search, then, once something is typed, the ones with **Can be found by name** on that the person may use. Signed out: only those, only while they take visitors, and only from two characters on. It is counted per caller address; too many answers 429.

`POST icon` body `{"query":"…"}`, answer `{"icon":"data:image/…"}` or null (`icon.rs`). Only for a client document: the server reads the picture the document names (`logo_uri`; ChatGPT has only this one), else `/apple-touch-icon.png`, `/favicon.svg` or `/favicon.ico` on the document's host, through the same guarded request as the document (public addresses only, no redirect, 200 KB), accepts PNG, JPEG, ICO, WebP and SVG by their content, and keeps it for a day. The browser never asks the other host. An app with only a claimed name gets no picture.

`request` is a sealed value (`StoreCore` codec, `seal_bytes` with associated data `outside-consent:v1`, `crates/modules/storage/src/codec.rs:138`)
holding the checked parameters, the client facts shown, the shown user id (or none) and an end 10 minutes away. So what was shown is what is approved,
with no table to fill. `POST approve {"request":"…"}` opens it, compares its user with the signed-in one, repeats all live checks and answers `{"redirect":"https://…?code=…&state=…&iss=…"}`.
A different signed-in user: 409 `{"error":"You are signed in as someone else now. Reload this page."}` Older than 10 minutes: 410 `{"error":"This request is too old. Reload this page."}`

### 2.2 Token, revoke, register

`POST /oauth/token`, form-encoded (axum `Form`, default feature, `Cargo.toml:127`).
- `authorization_code`: `code`, `client_id`, `redirect_uri`, `code_verifier`, `resource`.
- `refresh_token`: `refresh_token`, `client_id`, optional `resource` (must match when sent).
- 200: `{"access_token":"waa_…","token_type":"Bearer","expires_in":3600,"refresh_token":"war_…","scope":"agent"}`.
- 400 `{"error":"invalid_grant|invalid_request|invalid_target|unsupported_grant_type","error_description":"…"}`; 401 `invalid_client`.
- App-wide switch off, or a storage fault: **503** `{"error":"temporarily_unavailable"}` with `Retry-After`. Never `invalid_grant`, which makes Claude discard its refresh token.

`POST /oauth/revoke` (`token`): always 200. A known refresh or access token ends its connection (reason `client`).

`POST /oauth/register` (JSON): accepts `client_name` (≤ 80 characters), `redirect_uris` (up to 20, 3,072 bytes together); ignores the rest. Addresses that cannot be used (section 2.3) are left out, and the answer lists the kept ones; it is refused only when none is left. So an app such as Gemini may send the addresses of all its environments at once. A refusal says why in its answer and writes one warning to the log: the kind of fault and a number, never an address or a name. 201:
`{"client_id":"dcr.<sealed>","client_name":…,"redirect_uris":[…],"token_endpoint_auth_method":"none","grant_types":[…],"response_types":["code"]}`.
**Stateless**: the client id is itself the sealed registration (RFC 7591 appendix A.5.2), so there is no table, no clean-up and nothing to flood.

### 2.3 Client identity rules (pure functions, `rules/client.rs`)

- **Return address**: exact match with the client's list. `https` with a domain, no user info, no `#`; or `http` with host `localhost`, `127.0.0.1` or `[::1]`, port ignored.
  App-specific schemes (`something://`) are refused in v1; which clients that excludes is in section 13.
- **Client document**: `client_id` is an https URL, port 443, domain host, with a path, no user info, `#`, `.` or `..` parts. Fetched once per preview:
  no redirects, no proxy, address looked up once and every result public (`egress::public`, `crates/platform/src/egress.rs:90`), connection pinned to it, 5 s, 8 KB,
  JSON whose `client_id` equals the URL. It must allow `none`. No cache: consent is rare. The page shows the URL's host.
- The fetch (`https::read` in `/host`) shares its pinned client with `https::post`, which sends all call-backs.

## 3. The consent page

Files `web/connect/connect.html`, `connect.js`, `connect.css`, served by `webagent_webapp::pages::web_page` as the widget page is (`src/api/embed.rs:668`).
It works with the present cookie and policy without loosening either:
- **SameSite=Strict**: arriving from claude.ai sends no cookie, but the page is static; its own `fetch` is same-origin and does carry it.
- **form-action 'self'** (`src/api/mod.rs:813`): no form is posted across; Allow is a `fetch`, then `location.assign(redirect)`.
- `frame-ancestors 'none'` already prevents framing; no-store and `referrer-policy: same-origin` already apply.
- **Shape**: the app's icon, a dashed arrow, the agent's picture with "by WebAgent" below it (the WebAgent logo while no agent is known), the title, then what the state needs. The page is `web/connect/view.js`; `connect.js` holds only its requests. Components page, "Connecting outside agents", runs the same view with sample agents and sends nothing (`web/admin/gallery/connect-demo.js`).
- **Sign-in** happens on the page itself, with the form the sidebar and the chat use (`createAccountSignIn`, `web/components/account-sign-in/account-sign-in.js`). Once signed in, the same page asks the server again
  and shows what that account may allow; it does not reload. Second step, account creation and "Forgot password?" are that form's. A signed-out person is told who asks, but not the agent's name, unless visitors may connect.
- **After Allow** (and "Continue as visitor") the page says "You are connected as <username>" (or "as a visitor") and "Returning to <host>…", with a **Return now** button, and goes back by itself after 1.5 seconds.
- **Choosing an agent** (`/mcp`): a search above the form. Signed in, "Your agents" are listed at once; "Continue as visitor" waits until an agent is chosen.
- **Open registration**: the shell's `gate()` lets signed-out people through; this page does not use `gate()`.

**Confirm it is you** (decided: yes): an administrator allowing any of the three ways must have shown who they are within the last 10 minutes, in this sign-in (`confirmed_recently`, `crates/modules/accounts/src/sign_in_changes.rs`). Signing in counts
(user, 2026-12-26: no second password right after the first): the sign-in record holds `authenticated_at`, written only when somebody signs in, not when the app issues a sign-in again after a changed factor or makes one for a test or an agent's browser.
An older sign-in needs `POST /auth/reauth` (`reauth_fresh`). Without either, `approve` answers 403 `{"error":"Confirm it is you first","reauth":true}` and the page asks for the password or a passkey. This counts only here: changes to the account itself still need `reauth`.

Wording (Allow never has a remembered answer; the page never skips):
- Title: "Connect **claude.ai** to **<agent name>**", with the proven address of the client document; the name that document claims is not shown here. "to **WebAgent**" while no agent is known or may be named.
- Self-registered: title "Connect an app to **<agent name>**", a question mark as its icon, and the warning "We could not verify this app. It says its name is “<name>”. Continue only if you started this yourself." The lists and the chat label show name and address, with "(not checked)" for such an app.
- Signed in, below the title: "Signed in as <username>".
- `a2a`, `mcp_agent`: "It can send messages to this agent as you (<level>). They count toward your message allowance." "The agent runs tools for it."
- `mcp_tools`: "It can use all the tools your level (<level>) has with this agent, as you." "It can read this agent's instructions if your level can, and your other chats with this agent."
- Both, by the live setting: "This agent's approval mode decides what asks you first." and "Critical tools always ask you." or "The Tool guard is off for your level, so in Auto mode nothing asks you first."
- Administrator, warning style. `mcp_tools`: "You are an administrator. This includes administrator tools." `a2a`, `mcp_agent`: "You are an administrator. By asking this agent, it can make it use administrator tools." Shown to every administrator.
- Closing line: "You will return to <host>. It ends on <date>, and you can cancel it any time under Manage account, Connected agents. Continue only if you just started this yourself." Loopback: "to a program on this computer". Buttons **Cancel**, **Allow**.
- Signed out, where visitors may connect: under the sign-in form and "or", **Continue as visitor**, and below it: "No account needed. <host> can send messages to this agent, within the limits for visitors, and it can open the approval links it gets for you." (`mcp_tools`: "can use the tools a visitor has with this agent"), the approval mode and Tool guard sentences, and the closing line without Manage account, which a visitor does not have.
  In a browser that was a visitor before: **Continue as the visitor you were (last used <date>)** and **Start as a new visitor**. After a press all buttons wait for the answer.

One column at phone width, 44 px controls, existing button and tap-highlight components.

## 4. Data

### 4.1 Types (`crates/modules/outside_agents/src`)
```rust
pub enum Way { A2a, McpAgent, McpTools }                        // "a2a" | "mcp_agent" | "mcp_tools"
pub enum EndReason { Person, Client, AccountChanged, LevelRaised, TokenReuse, Expired, GuestRemoved, AddressChanged, Unused, Manager }
pub struct Connection { id, line_id, user_id, agent_id, way, created_at, expires_at, last_used_at, unused_after, ended_at, end_reason, client: ClientFacts }
pub struct ClientFacts { client_id, name, host, return_host, checked: bool }   // sealed
pub enum Standing { Open(Connection), Paused(Pause), Ended(EndReason) }
pub enum Pause { AppOff, LevelOff, NoAccess }
```

### 4.2 Tables (application database, `app.store.app_pool`; `CREATE … IF NOT EXISTS` at start, as `account_tokens`)
```sql
CREATE TABLE outside_connections(
  id TEXT PRIMARY KEY, line_id TEXT NOT NULL,
  user_id TEXT NOT NULL, agent_id TEXT NOT NULL, way TEXT NOT NULL,
  created_at INTEGER NOT NULL, expires_at INTEGER NOT NULL,      -- created_at + 30 days (a fixed token: as chosen), never updated
  last_used_at INTEGER, ended_at INTEGER, end_reason TEXT,
  unused_after INTEGER,                                           -- ends after this many seconds without use; added to older tables at start
  stopped_at INTEGER,                                             -- work of an ended connection is confirmed stopped
  client_key BLOB NOT NULL,                                       -- digest: client document address, or claimed name + return address without port
  visitor_proof BLOB,                                             -- digest of the browser's return cookie; visitors only
  value BLOB NOT NULL);                                           -- sealed: the address the tokens are for, ClientFacts, account generation, level id and administrator yes/no as shown on the consent page
CREATE INDEX outside_connections_line  ON outside_connections(user_id, agent_id, way, client_key);
CREATE INDEX outside_connections_proof ON outside_connections(visitor_proof) WHERE visitor_proof IS NOT NULL;
CREATE INDEX outside_connections_user  ON outside_connections(user_id, ended_at, expires_at);
CREATE INDEX outside_connections_stop  ON outside_connections(ended_at) WHERE ended_at IS NOT NULL AND stopped_at IS NULL;
CREATE INDEX outside_connections_end   ON outside_connections(expires_at) WHERE ended_at IS NULL;
CREATE TABLE outside_tokens(
  token_hash BLOB PRIMARY KEY, kind TEXT NOT NULL,                -- 'code' | 'access' | 'refresh'
  connection_id TEXT, user_id TEXT NOT NULL,                      -- connection_id is empty on an unused code
  created_at INTEGER NOT NULL, expires_at INTEGER NOT NULL, used_at INTEGER,
  parent_hash BLOB,                                               -- the refresh token this pair came from
  superseded_at INTEGER,                                          -- a sibling pair was used instead
  value BLOB NOT NULL);                                           -- sealed; a code holds the whole approved request
CREATE INDEX outside_tokens_connection ON outside_tokens(connection_id);
CREATE INDEX outside_tokens_parent     ON outside_tokens(parent_hash) WHERE parent_hash IS NOT NULL;
CREATE INDEX outside_tokens_user       ON outside_tokens(user_id);
CREATE INDEX outside_tokens_end        ON outside_tokens(expires_at);
```
Tokens are 32 system-random bytes as hex with a prefix (`wac_` code, `waa_` access, `war_` refresh, `wat_` fixed, stored as kind `access`); only SHA-256 is stored, as in
`crates/modules/accounts/src/account_tokens.rs:62`. At 68 characters they can never be taken for a 72-character widget token (`src/api/auth.rs:95`).

Built (A3, moved in R3): `crates/modules/outside_agents/host-storage/src`: `store.rs` (tables, `end`, `pass`), `standing.rs` (`check`, `still_open`, `carried_on`),
`work.rs` (`allowed`); and `crates/modules/outside_agents/host/src/tokens.rs` (`issue_code`, `exchange`, `refresh`, `revoke`). They take the storage handle and the time, not the whole `App`. `service` runs `schema` once and `pass` every minute.
An ended connection's row is deleted only after `stopped_at` is set.

### 4.3 State changes

| From | Event | To, in one `BEGIN IMMEDIATE` transaction |
| --- | --- | --- |
| nothing | Allow, or Continue as visitor | code row (60 s) |
| code unused | valid exchange | code `used_at` + `connection_id`; connection row; access and refresh rows; audit event |
| code used | same code again | connection ended `token_reuse`; answer `invalid_grant` |
| refresh unused | refresh | that row `used_at`; new access (≤ 1 h, ≤ connection end) and refresh (= connection end) |
| refresh used ≤ 60 s ago, none of its new pairs refreshed yet | refresh again (lost answer) | a second new pair with the same `parent_hash`; no alarm |
| refresh unused, a sibling with the same `parent_hash` exists | refresh | as usual, and the sibling pair gets `superseded_at`: its access token still works until its own end, at most an hour |
| refresh with `superseded_at` | refresh | connection ended `token_reuse`; `invalid_grant`. Two holders were using one connection |
| refresh used > 60 s ago, or one of its new pairs was refreshed since | refresh again | connection ended `token_reuse`; `invalid_grant` |
| open | cancel, client revoke, account changed, level raised, guest removed | `ended_at`, `end_reason`; its token rows deleted (used refresh rows too: any later use is simply `invalid_grant`) |
| open | `expires_at` passed, or unused for `unused_after` seconds | refused by time at once; the minute pass writes `expired` or `unused` |
| nothing, or a fixed token replaced | Create a token, Replace | connection row and one access row with the connection's own end; a replaced one ends in the same transaction |
| open | cancel by a person who manages the agent | as cancel, with the reason `manager` |
| ended | stop confirmed | `stopped_at` |

Exchange and refresh repeat steps 2-4 of section 5 first. A failed step 2 ends the connection. A paused connection may still refresh, so it survives the pause.
The PKCE check, client id, return address and resource are compared before the transaction and the code is spent only by `UPDATE … WHERE used_at IS NULL RETURNING`.
**Line.** The exchange looks for the newest row, ended or not, with the same `user_id`, `agent_id`, `way` and `client_key` and takes over its `line_id`; none found: a new one. For a person with an account the sign-in is the proof, so two
computers with the same client share one line and can use each other's chats, which are that person's own. A visitor reaches the same `user_id` only through section 7.
Ended rows are deleted 30 days after ending (a visitor's row: when its guest is deleted, so the way back stays), tokens 7 days after use or expiry, at most 500 rows a pass.
A person may hold at most `connections_per_person` open connections, counted inside the exchange transaction ("Cancel one under Manage account, Connected agents.").
Several connections of one client are allowed: two computers with Claude Code share one client id.

## 5. The check on every request

Built with P2 as `caller(app, origin, parts, address)` (`crates/modules/outside_agents/protocols/src/caller.rs`; other places call it `outside::bearer`). Each protocol's handler calls it before it reads the body and writes the refusal in its own form. The `Origin` check of `protocols.md` section 2 is in it too. It calls one function:

`check(store, token, resource, now) -> Standing`, in this order:
1. Token row: kind `access`, not expired. Connection: not ended, not expired, made at exactly this address (audience); the agent and the way come from the connection.
2. An address with a short name still leads to the connection's agent. Otherwise end the connection (`address_changed`): the owner changed the name. A code is refused at the exchange for the same reason.
   Account through `account_by_id`: active, approved, not a test account, same `generation`. Otherwise end the connection (`account_changed`).
3. App-wide switch.
4. `live_access(user, agent)` (`crates/modules/access/src/authority.rs:590`), which itself refuses guests when registration is not open, blocked people,
   stopped owners and inactive agents; then `admitted()`.
5. The level is not higher than the one the person allowed: the stored level still exists and the present one does not stand before it in the agent's order of levels (`capabilities.rs`, Operator first, Visitor last), and an account that was not an administrator still is none.
   Otherwise end the connection (`level_raised`): 401, so the client signs in again and the person sees the new level and the warnings. Line and chats stay. A lower level just goes on with less.
   `live_access.capability_level.outside_access` has this way on.
6. Caps (section 9). `admit_call` is separate and is called only for work that starts.

Then it gives the handler the app with `store = for_user` and `identity` set, and the connection, and calls `note_account`. After work started or ended the handler calls `wake`
(`webagent_engine::wake::notify(&app.control_dir)`, as root `src/wake.rs:5` does).

| Result | Answer |
| --- | --- |
| no, unknown, expired or ended token | 401 + `WWW-Authenticate` (with `error="invalid_token"` when one was sent) |
| token made at another address | 401, the same |
| app-wide switch off, no public address (`V3_PUBLIC_ORIGIN`), impossible short name | 404, with or without a token |
| `Origin` present and not `https://` | 403 |
| `Paused` by the level or the person's access | **403** "Outside access to this agent is switched off for you. Ask the agent's owner.", no `WWW-Authenticate`, so a client does not loop through sign-in |
| cap reached | 429 with `Retry-After`. Requests without a valid token count per caller address (`request_limits::outside_refused`), because hosted assistants share their addresses |

Two callers without an HTTP request use `still_open(app, connection_id) -> Standing` (steps 1 without a token, 2-5):
the **run's dispatch before each tool call and model call** (through `outside_allowed`, `direct-tools.md` 6.2), and **every open stream every 3 seconds**.
`carried_on(app, connection_id) -> Option<Connection>` is for work that starts later by itself (a notice, an automation): an open or paused connection gives itself; one that ended only because its 30 days were over gives the newest open connection of the same line; one that ended for any other reason gives none, and the work does not start. A stream also ends at token expiry.
`last_used_at` is written at most every 5 minutes per connection.
The app's Designer agent (`docs/designer-agent.md`) is never open to an outside agent: `rights` answers as for an agent the person may not use, so nobody can allow a connection to it and an existing one pauses.
Hidden chats (`designer_hidden`, `module_silent`) stay out of every session tool (R5): `in_scope` and `session_in_reach` in `abilities/Core/agent_management/tools/shared/orchestration.rs` answer as for an unknown id, for the app's own agents too (except the chat itself, and the sub agent of a silent chat that answers its parent), and `module_events` passes on no event of a `designer_hidden` chat, so no watch or automation follows one. Still to do with each protocol part that lists or reads chats (P1-P5).

## 6. The credential kind `OutsideAgent`

Added in `crates/modules/access/src/identity.rs:10`; name `outside_agent`; `Identity.agent_id` = the agent, `credential_key` = the connection id, `auth_epoch` = none.

| Question | Answer | Where |
| --- | --- | --- |
| Accepted by any existing `/api/v3` route | no | `auth` reads cookies and 72-character widget tokens only; nothing changes |
| Accepted on the address it was made at (`/mcp` or `/a/{short name}/…`) | yes | `outside::bearer` |
| `restricted()`, `restricted_document()` | yes | identity.rs:44, 56 |
| `admin_power()` (administrator HTTP routes) | no, even for an administrator | :107 |
| Administrator **tools** in a run | yes, from the run's `live_access` principal | run part; never from this kind |
| `may_change_settings()` | no | :119 |
| `effective_role()` | the account's role, but administrator becomes user | :124 |
| Test accounts | never | `kind_matches_account` :115 |
| Guests | yes, only their own connection | step 4 above |
| Approve, deny or stop an approval | no | `src/api/user.rs:1067`, new refusal |
| Enter a credential | no | `crates/modules/abilities/host/vault.rs:15` |
| Save a Git token | no | `src/api/git_hosts.rs:595`, `:629` |
| Allow a browser site | no | `crates/modules/browser/host/browser.rs:625` |
| Answer or dismiss a form over the app's own route | no; what its person fills in inside the outside agent comes over MCP (`protocols.md` 6.2) | `crates/modules/chat/host/api/panel_answer.rs:114` |
| Make, list or cancel connections; create handover links for another request | no | not mounted for it |
| Upload, download, notifications stream, billing, account | no | no route |

The five handlers refuse through one line, `identity::refuse_outside(&app)?` (reads `app.identity`), answering 403
`{"error":"Only the person can do this in the app"}`. It is a second barrier: the kind cannot reach them.
Adding an enum value makes the compiler list every `match`; the places that compare kinds without a `match` were read (`src/api/embed.rs:1550`,
`notifications/host/callbacks.rs:73`, `accounts/src/email.rs:34` which demands `person`) and need no change.

### Route table and mounting

`src/api/credential_routes.rs` gets one row for each new route: `public(...)` for `/mcp`, `/a/*`, `/oauth/*`, `/.well-known/*`, `preview`, `visitor`; `none(...)` for the rest,
so widgets and agent browsers cannot use them. `credential_routes_tests.rs` `MOUNTS` (:11) gets the new router functions, and `route_guard_table.rs` is regenerated.
Root `src/api/mod.rs` only merges: `outside::router()` inside `auth`;
`outside::optional_router()` with `optional_auth::optional` as `/panel` has (:717); `outside::public_router(app)` in the outer router.
`robots()` (`crates/modules/webapp/src/pages.rs:264`) also disallows `/a/` and `/oauth/`.
There are no CORS headers: browser pages on other sites cannot call these addresses. `visitor` checks `Origin` itself; `approve` has the cookie, CSRF token and Origin check of `auth`.

## 7. Visitors

**Allowed when** registration is open **and** the Visitor level has this way on **and** the agent takes app visitors: Visitors chosen under Members and access, and the shared link on with an owner's plan that allows
public visitors, or the app's own agent. The last three are exactly `guest_target(app, agent, true)` (`crates/modules/access/app/src/guest_rules.rs`; the consent page asks `guest_target_of`, the same rule on the store alone). A suspended owner and the Designer agent take none. Because it is the same rule,
`membership_from` (`crates/modules/access/src/membership.rs`) already gives such a guest the Visitor level: **no membership is written**, and turning visitors off
pauses these connections at the next call. An agent that takes visitors only through its website widget does not take outside-agent visitors; the Abilities card says which setting to change (8.2).

`POST visitor {"request":"…","line":null}`: Origin check; `app.gate`; the rule above; then one of two paths.

- **New visitor**: the outside cap below; `create_outside_guest_account` (an ordinary guest whose account record has `outside_visitor: true`); `guest_entry_created`; `webagent_app_state::guest_created` (`crates/app-state/src/lib.rs:165`); then the code. These are the steps of the widget's
  `guest` (`src/api/embed.rs:1103-1167`) minus the membership. The answer sets the return cookie when the browser has none: `v3_outside`, 32 random bytes, HttpOnly, Secure, SameSite=Strict, path `/api/v3/oauth/consent`, 400 days. Only its SHA-256 is stored.
- **The earlier visitor** (`line` from `earlier_visitors`): the cookie's digest, agent, way and client must match a stored row whose guest still exists and is still a guest; then the code for that same guest. Nothing is created or counted.
  Otherwise 409 `{"error":"That earlier visit is no longer available. Start as a new visitor."}`

**One guest per connection (C4).** Later calls are known by the token alone, so any number of server addresses is one guest. There is never one guest for a product: another person has no such cookie and gets another guest.
The existing `v3_browser` id is not used as proof: it is kept in the guest log's details and a website widget may send its own (`src/api/embed.rs:1129`). A browser that lost its cookies, or another browser, is a new visitor.

**Counting.** Outside guests are not counted per address, per browser or app-wide. They have one cap per agent and day: the lowest of `visitors_per_agent_per_day`, the plan's ceiling and the agent's own "New guests per day" (`GuestTarget`).
They are written to the guest log with the outcome `admitted_outside`. The existing caps count only `admitted` (`crates/modules/accounts/src/guest_log.rs:119, 139, 163`), so app and widget guests are neither helped nor hurt, and an older release ignores these rows.
The general per-address request cap on `/api/` still applies to pressing the button.

**The agent's people limit.** An owner's plan allows a number of different people per agent in 30 days (`agent_users`, 20 on Free; `agent_admission` in `crates/modules/storage/host/src/requester_quota.rs`). Outside guests are not counted there and are not refused by it, or a stranger's outside agent could fill it with throw-away guests and shut out new members.
The guest's account record carries the mark (`LiveAccess::outside_visitor`), so a run the visitor starts by typing on the page behind a link takes no place either; the daily cap above is their limit. The number of people **at the same moment** and the owner's total of runs do count them, as they protect the server.

The guest's chats follow the agent's guest retention (30 days without use, by default). A direct tool call counts as use of its chat, though it writes no chat message (`direct-tools.md` 4.2). A guest is not removed while one of its connections is open, or ended less than 7 days ago, so renewing on day 30 finds the same guest. The guest clean-up (`src/api/accounts/guest_retention.rs:336`, next to `forget_visitor`) also ends the guest's connections and deletes their rows, tokens, links and pages (`kept_until` and `forget_guest` in `crates/modules/outside_agents/host/src/visitor.rs`).
A visitor who later registers in that browser does not take this guest over, since the browser never signs in as it.
**Consequence**: an outside agent running without any person needs a person once, in a browser, to press a button, and again every 30 days (same visitor, by the return cookie). Only a signed-in account can make a token that works longer ([tokens.md](tokens.md)).

## 8. The switches

### 8.1 Saved field
In `CapabilityLevel` (`crates/modules/access/src/capabilities.rs:13`):
```rust
#[serde(default, skip_serializing_if = "OutsideAccess::is_off")]
pub outside_access: OutsideAccess,
#[derive(Default)] #[serde(default, deny_unknown_fields)]
pub struct OutsideAccess { pub a2a: bool, pub mcp_agent: bool, pub mcp_tools: bool }
```
- All off in `Default` and in `refused()`. Not touched by `effective`, `follow_upper` or the ladder order check: a lower level may have a way that a higher one lacks.
- Saved by the existing `PUT /agents/{id}/capability-levels/{level}` (`src/api/ability_admin.rs:397`), with its authority check, revision and audit record. The body is the whole level, so no route is added.
- New custom levels copy another level at `web/pages/agent/members/levels.js`; the server forces the field off for a level id that did not exist, so the rule does not depend on the page.
- An administrator is not a level of its own. On each agent an administrator has the level that agent gives them (Operator on agents they own). Administrator tools need that level's `mcp_tools` switch.

### 8.2 Card on the Abilities page
`web/pages/agent/abilities/outside-access.js`, after the Runtime card, for people who manage the agent, for the level chosen on the page.
A switch is drafted until Save like the rest (`draft.js` names each change and sends the field only once a way is on). There is no card for the Designer agent.

- **Switches**, all off at first: **Ask this agent (MCP)**, **Ask this agent (A2A)**, **Use this agent's tools directly (MCP)**. The last one carries a warning: the assistant chooses the tools itself, also those that
  change or send things, and can read what they read. For Operator, when the owner and the reader are administrators, it adds that administrators' tools are included.
- **Tool guard line**, for all three ways, following the page as it is edited. On: critical tools always ask the person first. Off: they are treated like any other tool and in Auto mode nothing asks first; the line names what switched it off: this
  level, a level above it, or the agent's Task Progress setting. The card never changes that setting. A guard counts as `RuntimeLimits::meet` counts it.
- **Visitor level**: "Anyone who has a link can use this agent without an account, within the guest limits.", or what has to be allowed first when visitors are not let in (the same check as Continue as visitor, without the level switch).
  While the agent takes no visitors, the page's picker does not open this level at all and says why ([web-chat-config.md](../web-chat-config.md), "Controls per member level").
- **App-wide switch off**: the card stays, says so, and says that an administrator changes it under App → All Settings. Meanwhile a way can be switched off but not on, and no address is shown.
- **How people connect**: the same at every level. *Common WebAgent link* (`/mcp`) with the switch **Can be found by name**, off at first and drafted until Save like the others. *This agent's own link* (`/a/{short name}/mcp`), with its short name and a link to Identity, Profile, where it is changed; the A2A address is listed too while that way is on. When no way is on for the level, the block says that its people cannot connect; when both MCP ways are on, that the person chooses on the connect page. Each address has a Copy button, under the address at phone width.

The page's main read (`GET /agents/{id}/abilities`) carries what the card needs besides the level:
`outside_agents: {enabled, addresses: {common, mcp, a2a} | null, short_name, findable, visitors, can_switch, administrator_tools}` (`crates/modules/outside_agents/host/src/card.rs`); `addresses` is null without a public https origin.

Members have **Connect your assistant** (`connect-assistant.js`) with the agent's own links on its **Permissions & Actions** page, only while their own level has a way on and the app-wide switch is on.
Its data is `outside_access: {addresses}` in `GET /agents/{id}/access-summary`: only the ways open to that person, absent when nothing is open.

**Short name** (Identity, Profile, `web/pages/agent/identity/short-name.js`): the page says while the person types whether a name is free, and asks before saving, because the old links stop at once, the shared chat link included, and everyone connected through them has to connect again.

### 8.3 App-wide switch and plan rule
`outside_agents.enabled` in `config/access/policy.json`, false at first; an administrator changes it in All Settings (`access.outside_agents.enabled`). The limits of the section are read from the same file and are not offered there;
keys and starting values are in section 3.2 of the overview. Read by `Settings::live`; a missing or unreadable section means **off**.
**Plan rule: every plan.** The card says so, and that this use counts toward the level's limits and the owner's plan.

### 8.4 Switch off
Off means **paused**, not ended: calls get 403, streams close within 3 seconds, runs of the connection are refused at their next model or tool call, visitors cannot connect, handover pages refuse.
Back on within the 30 days, it works again without reconnecting. Nothing is hooked into the level save; everything reads the live value.
A call already running at that moment finishes, which is how access changes work today (`stop_runs_now`, `crates/app-runs/src/lib.rs:297`).

## 9. Limits

| What | Cap | Key |
| --- | --- | --- |
| Calls that start work (a message, a direct tool call) | `calls_per_minute` | connection. `admit_call(app, connection) -> Result<(), wait>` is called by the protocols part, which words the refusal |
| Any request with a valid token | `requests_per_minute` | connection |
| Open streams | 32, existing `stream_slot` (`request_limits.rs:292`) | person |
| `/oauth/*`, `/.well-known/*`, the public A2A card | existing per-address `api` cap | address: `per_address` (`request_limits.rs:179`) tests a small path list instead of `/api/` |
| `/mcp` and `/a/*` without a valid token | the same cap, counted only on failure | address, because hosted assistants share addresses |
| Client document fetches and registrations | `setups_per_minute`, all callers together | app, `hit_shared` |
| Outside guests | own daily cap per agent | section 7 |

`/mcp` and `/a/*` deliberately do not enter `per_address`. Counters live in memory and start at zero after a restart, like the existing ones. When the client address is unknown, only the app-wide counts apply; so one sender can use up
`setups_per_minute` and delay **new** connections for a minute at a time. Existing connections are not affected. This is an accepted risk to record under ANON-6.
Body size (2 MB) and the 30-second body timeout already cover all routes; registration and token bodies are capped at 16 KB.

## 10. Lists and cancel

Built (A7): `crates/modules/outside_agents/host/src/connections.rs`.

- **Manage account, "Connected agents"**: the component `web/components/connected-agents/`, also on the agent's own pages ([tokens.md](tokens.md), section 4), as a row in the group Account of `account-page.js`. Each entry: name, host, "(not checked)" when self-registered, way in words with the agent's name, connected, last used, ends on, **Cancel**. Paused entries say why (outside agents off, way off for the level, no access to the agent; in the last case the agent has no name in the list).
  Left out for guests, and while outside agents are switched off and none is connected.
- A client the person stopped ([handover.md](handover.md), Stop) says so and has **Let it continue**, which uses the route of the chat in which Stop was pressed. It lets go every connection of that client with that agent.
- `GET` answers `{available, more, connections}` with the open and paused ones only, newest first, 100 at most (`more` says that there are older ones). Reading the list checks each one, so one whose basis is gone ends here too.
- `DELETE` answers `{"ended":true,"stopping":false}`, also when it had already ended; `stopping` is true when its running work could not be stopped at once and the minute pass tries again. Someone else's id is 404 "Connection not found", for an administrator too; whoever manages the agent cancels on the agent's page, by its own route. Both routes take a person's own sign-in only: guests, widgets, agent browsers and handover pages are refused.
- Confirm text: "Cancel <name>? It loses access now. Its running work and the automations it made stop. Chats stay." with **Keep it** and **Cancel connection**.
- Audit events `outside_connection_created` and `outside_connection_ended` (ids, way, reason, who; never a token) are added to `access_audit` (`crates/modules/access/src/repository.rs:127`).
- Connect notice: `Change::OutsideAgentConnected` (`crates/modules/accounts/src/sign_in_changes.rs:12`), written by the exchange. Its text is fixed, because the client's name is unverified; the name appears in the list.

**Cancel, `end(app, id, reason)`**
1. One transaction: `UPDATE … SET ended_at … WHERE ended_at IS NULL`, delete its token rows, audit. From here every check fails.
   The same transaction ends its handover links and pages.
2. `stop_work`: `stop_connection_runs` cancels the runs carrying this connection id, and `requests::end_for_connection` ends what they still ask the person for and closes it on their screen (`close_on_screen`). A person's Stop is no such request: it stays and holds the client when it connects again. An automation the connection made is paused when it is next due (`carried_on`).
   Then `close_chats` closes terminals, browser and host jobs of the line's chats (`stop_session_runs`), not while another connection of the line is open, and not in a chat where the person has unfinished work of their own. Cancel waits for the runs, not for this.
3. `stopped_at`. The minute pass (`service.rs`) does step 2 for every ended row without it, whatever ended it, writes `expired`, and prunes. So the runs of a connection that ended by itself, or was given up by its client, are stopped within about a minute; their next step is refused before that.

Today's stop functions select by account and agent only (`stop_runs`, :206), and stopping by agent would also stop the person's own chats. So `app-runs` has, since release H5b (Stop needed it first), `stop_connection_runs(caller, connections, cause)`, where `caller` is the app bound to the person's account. It ends the runs' background tasks too.
A write in progress goes to `recovery` as it does today, and is never repeated. The chats stay, readable and usable by the person in the app.

## 11. Restart, repeat, two at once, rollback

| Case | Result |
| --- | --- |
| Restart | Connections and tokens are in the database. The page's sealed request survives (same key). A cancel cut off between steps 1 and 3 is finished by the minute pass |
| Allow pressed twice | two codes; the unused one dies in 60 s; no connection without an exchange |
| Continue as visitor pressed twice | button disabled at once; a real double call makes two guests, both counted by the cap and cleaned up |
| Reconnect after 30 days | the same line: chats, requests and tasks usable again |
| Same code twice, at the same moment | the transaction lets one win; the other ends that connection. The client must sign in again (OAuth rule) |
| Same refresh twice within 60 s | both succeed; no sign-out from a lost answer. From the next refresh on only one of the two pairs lives |
| Cancel and refresh together | whichever commits first; the refresh re-reads `ended_at` inside its transaction, so no token outlives a cancel |
| Two connects at the cap | counted in the exchange transaction; the second gets `invalid_grant` with the reason |
| Password change, authenticator or passkey change, deactivation | generation changes (`second_factor.rs:178`, `access_records.rs:212`), all the person's connections end at their next use. A plan change does not; a raised role or level ends the connections of the agents concerned (section 5, step 5) |
| Agent deleted or stopped | paused by `live_access`; rows expire by date |
| Rollback, one release | The old release has no such addresses (404) and ignores the tables, the policy section and tokens. Forward again: connections work. A cancel is not possible meanwhile, but nothing answers either |
| Rollback past release A1 with a switch saved on | **Unsafe**: `CapabilityLevel` refuses unknown fields, so that agent's levels would not load. Hence A1 ships alone and early, and the rollback note says: switch all ways off first |
| Restoring an old backup | removed connections, tokens, links and pages return: the statements in `docs/restore-development.md` end them all before the start, as if the person had cancelled them, so nothing they began goes on. The minute pass stops the runs the backup held |

## 12. Security rules, files and releases

### 12.1 Rules and tests

| Rule (docs/security-spec.md) | Upheld by | Test |
| --- | --- | --- |
| AUTH-1 identity only from middleware | `outside::bearer` builds it from the connection row | a request naming another user, agent or way in its body changes nothing |
| AUTH-3 | `approve` inside `auth`; `visitor` Origin check | foreign or missing Origin and CSRF refused |
| AUTH-7 bearer digests, capped, limited | tables, section 9 | no token text in the database file, logs or errors |
| AUTH-8 no bearer gives administrator power | kind table | administrator's token gets 401 on every administrator route |
| AUTH-10, ANON-6 | the outside cap per agent; shared caps | the cap refuses; app and widget caps are unchanged by outside guests; existing connection works while setups are flooded |
| A visitor's chats never reach a stranger (C4) | `v3_outside` digest, client and guest all match | other browser, other client, other agent, deleted or upgraded guest: no earlier visitor offered, and a forged `line` is refused; one connection from three addresses is one guest |
| AUTH-16 | connect notice | entry and mail queued once per connection |
| ANON-1 | public route rows and inventory | `every_route_is_classified` |
| new AUTH-19: an outside connection reaches one agent, one way, for 30 days or as long as the maker of a fixed token chose, is rechecked at each call, and can approve nothing | sections 5, 6 | below |

Named tests: every kind against every route row; wrong audience for all agent and way pairs; PKCE missing, `plain`, wrong; code replay ends the connection; refresh race, 60 s and older, and both chains used afterwards; level raised, lowered and removed, account made administrator; end date never moves; each step of section 5 failing alone, on a request, a stream and `still_open`;
unknown and real agent give byte-equal 401, resource document and preview refusal; return-address cases (port, path, user info, `#`, look-alike hosts); client document: private and mixed addresses, redirect, oversize, slow, wrong `client_id`, ChatGPT's shape with `none` only in the list;
page tests at phone and desktop width: signed out, signed in, guest cookie, second step, self-registered, loopback, administrator, visitor, cancel. Tests set policy values themselves and never assert a live value. No test calls a vendor or needs an idle app.

### 12.2 Files and crates

- New `crates/modules/outside_agents` (`webagent-outside-agents`: `rules/{client,request,consent}.rs`, `store.rs`, `settings.rs`) and `crates/modules/outside_agents/host` (routers, `bearer`, `check`, `still_open`, fetch, `start`). No OAuth library: `ring`, `sha2`, `rand`, `reqwest` are already in the lock file.
- Changed: `crates/modules/access` (`identity.rs`, `capabilities.rs`, `configuration.rs`, `repository.rs`), `access/app/src/request_limits.rs`, `accounts/src/sign_in_changes.rs`, `crates/app-runs/src/lib.rs`, the five refusing handlers, `src/api/{mod,credential_routes,route_guard_table}.rs`, `src/api/agent_members.rs`, `src/api/accounts/guest_retention.rs`, one start line in `src/app.rs`, `webapp/src/pages.rs`, workspace `Cargo.toml` and lock.
- Web: `web/connect/*`, `web/shell/sign-in/sign-in.js`, the pages in sections 8 and 10.
- Docs: new `docs/outside-agents.md` (status "in progress" until the last release), `docs/security-spec.md`, `docs/restore-development.md`, `docs/guest-accounts.md`.

### 12.3 Releases (all invisible until the app-wide switch is turned on)

The order across all parts is in section 6.

| # | Contents | Finished when |
| --- | --- | --- |
| A1 | `outside_access` in levels, forced off for new levels; policy section and descriptors. No reader, no page | levels saved before load byte-equal; a saved switch round-trips; missing or broken section reads as off. Rollback: safe while no switch is on |
| A2 | Kind `OutsideAgent`, `refuse_outside` in the five handlers | the kind table above passes as a test; every existing sign-in test is unchanged |
| A3 | New crates: rules, tables, token exchange, refresh, revoke, `end`, `check`, `still_open`, minute pass. Nothing mounted | store tests pass, including the two-at-once and restart cases |
| A4 | Public documents, `/oauth/*`, client document fetch, limits, route rows | with the switch off, all answer 404 (documents) or 503 (token); in tests with it on, a scripted client gets both documents and a client id |
| A5 | Consent page for signed-in people, `approve`, connect notice, `bearer` on a test-only address | scripted client completes connect, call, refresh, cancel; page checked at phone and desktop width |
| A6 | Visitors and guest clean-up | a visitor connects; the outside cap refuses; reconnecting returns the same guest and chats, another browser does not; a removed guest's connection is dead |
| A7 | The person's list, cancel, restore step | cancel stops a running test run of that connection and leaves the person's own run going |
| A8 | Abilities card, address block, docs current | switches save, draft and show at both widths; a level without the way gets 403 |

A3-A6 are needed before the protocols part can mount its addresses; A7 needs the run part's connection id on runs. A8 is last, after the run, handover and protocols parts.
Turning the app-wide switch on for the development app is then a settings change, followed by one real connection from Claude and one from ChatGPT.
**Undo at any time**: turn the app-wide switch off.

## 13. Not verified

- Nothing was run. No real Claude or ChatGPT connection was tried; their behaviour comes from their published pages and ChatGPT's client document, read on 2026-12-24.
- Which other clients use app-specific return addresses (`something://`) or lack `resource`. Those would be refused in v1. Cursor's page could not be read.
- Whether Cloudflare passes `/.well-known/*` and vendor server traffic to `/a/*` unchallenged on the development domain.
- How clients present a plain 403 for a paused connection.
