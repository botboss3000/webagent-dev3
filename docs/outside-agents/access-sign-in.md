---
status: current
summary: Signing in an outside agent: addresses and answers, client identity, the connect page, the credential kind
covers: crates/modules/outside_agents/src/address.rs, crates/modules/outside_agents/src/client.rs, crates/modules/outside_agents/src/request.rs, crates/modules/outside_agents/host/src/clients.rs, crates/modules/outside_agents/host/src/consent.rs, crates/modules/outside_agents/host/src/routes.rs, web/connect/*
---

# Design, part ACCESS: signing in and the connect page

> **Built and live**; the switch for the whole app decides whether anybody can use it. Written as the design, so some sentences still say what will be built. The [overview](../outside-agents.md) wins where the two differ.
> Read [security.md](security.md) before changing or building any part of this.

Section numbers are shared by the three pages of this part, so each number exists once: 1, 5, 7 to 11 and 13 in [access.md](access.md); 2, 3 and 6 in [access-sign-in.md](access-sign-in.md); 4 and 12 in [access-data.md](access-data.md).

The words way, connection, line and level switch are explained in [access.md](access.md).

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
- `guard_on`: whether the level's Tool guard is on and the agent's guard mode enforces. `earlier_visitors`: only with a valid return cookie (section 7 of [access.md](access.md)).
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

### 2.3 Client identity rules (pure functions, `crates/modules/outside_agents/src/client.rs`)

- **Return address**: exact match with the client's list. `https` with a domain, no user info, no `#`; or `http` with host `localhost`, `127.0.0.1` or `[::1]`, port ignored.
  App-specific schemes (`something://`) are refused in v1; which clients that excludes is in section 13 of [access.md](access.md).
- **Client document**: `client_id` is an https URL, port 443, domain host, with a path, no user info, `#`, `.` or `..` parts. Fetched once per preview:
  no redirects, no proxy, address looked up once, IPv4 only and every such result public (`egress::public`, `crates/platform/src/egress.rs`), connection pinned to it, 5 s, 8 KB,
  JSON whose `client_id` equals the URL. It must allow `none`. No cache: consent is rare. The page shows the URL's host.
- The fetch (`https::read` in `/host`) shares its pinned client with `https::post`, which sends all call-backs.

## 3. The consent page

Files `web/connect/connect.html`, `connect.js`, `connect.css`, served by `webagent_webapp::pages::web_page` as the widget page is (`src/api/embed.rs:668`).
It works with the present cookie and policy without loosening either:
- **SameSite=Strict**: arriving from claude.ai sends no cookie, but the page is static; its own `fetch` is same-origin and does carry it.
- **form-action 'self'** (`src/api/mod.rs:813`): no form is posted across; Allow is a `fetch`, then `location.assign(redirect)`.
- `frame-ancestors 'none'` already prevents framing; no-store and `referrer-policy: same-origin` already apply.
- **Shape**: the app's icon, a dashed arrow, the agent's picture with "by WebAgent" below it (the WebAgent logo while no agent is known), the title, then what the state needs. The page is `web/connect/view.js`; `connect.js` holds only its requests. Components page, "Connecting outside agents", runs the same view with sample agents and sends nothing (`web/admin/pages/components/connect-demo.js`).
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
Root `src/api/mod.rs` only merges, from `crates/modules/outside_agents/host/src/routes.rs`: `signed_in_router()` inside `auth`, and `public_router()` in the outer
router. The protocol addresses come from `router()` and `a2a_router()` of `crates/modules/outside_agents/protocols`.
`robots()` (`crates/modules/webapp/src/pages.rs:264`) also disallows `/a/` and `/oauth/`.
There are no CORS headers: browser pages on other sites cannot call these addresses. `visitor` checks `Origin` itself; `approve` has the cookie, CSRF token and Origin check of `auth`.
