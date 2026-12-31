---
status: current
summary: Outside-agent connections in the database: types, tables, state changes, rules and their tests
covers: crates/modules/outside_agents/src/connection.rs, crates/modules/outside_agents/host-storage/src/store.rs, crates/modules/outside_agents/host-storage/src/standing.rs, crates/modules/outside_agents/host-storage/src/work.rs
---

# Design, part ACCESS: data, rules and tests

> **Built and live**; the switch for the whole app decides whether anybody can use it. Written as the design, so some sentences still say what will be built. The [overview](../outside-agents.md) wins where the two differ.
> Read [security.md](security.md) before changing or building any part of this.

Section numbers are shared by the three pages of this part, so each number exists once: 1, 5, 7 to 11 and 13 in [access.md](access.md); 2, 3 and 6 in [access-sign-in.md](access-sign-in.md); 4 and 12 in [access-data.md](access-data.md).

The words way, connection, line and level switch are explained in [access.md](access.md).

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

Exchange and refresh repeat steps 2-4 of section 5 of [access.md](access.md) first. A failed step 2 ends the connection. A paused connection may still refresh, so it survives the pause.
The PKCE check, client id, return address and resource are compared before the transaction and the code is spent only by `UPDATE … WHERE used_at IS NULL RETURNING`.
**Line.** The exchange looks for the newest row, ended or not, with the same `user_id`, `agent_id`, `way` and `client_key` and takes over its `line_id`; none found: a new one. For a person with an account the sign-in is the proof, so two
computers with the same client share one line and can use each other's chats, which are that person's own. A visitor reaches the same `user_id` only through section 7 of [access.md](access.md).
Ended rows are deleted 30 days after ending (a visitor's row: when its guest is deleted, so the way back stays), tokens 7 days after use or expiry, at most 500 rows a pass.
A person may hold at most `connections_per_person` open connections, counted inside the exchange transaction ("Cancel one under Manage account, Connected agents.").
Several connections of one client are allowed: two computers with Claude Code share one client id.

## 12. Security rules, files and releases

### 12.1 Rules and tests

| Rule (docs/security-spec.md) | Upheld by | Test |
| --- | --- | --- |
| AUTH-1 identity only from middleware | `outside::bearer` builds it from the connection row | a request naming another user, agent or way in its body changes nothing |
| AUTH-3 | `approve` inside `auth`; `visitor` Origin check | foreign or missing Origin and CSRF refused |
| AUTH-7 bearer digests, capped, limited | tables, section 9 of [access.md](access.md) | no token text in the database file, logs or errors |
| AUTH-8 no bearer gives administrator power | kind table | administrator's token gets 401 on every administrator route |
| AUTH-10, ANON-6 | the outside cap per agent; shared caps | the cap refuses; app and widget caps are unchanged by outside guests; existing connection works while setups are flooded |
| A visitor's chats never reach a stranger (C4) | `v3_outside` digest, client and guest all match | other browser, other client, other agent, deleted or upgraded guest: no earlier visitor offered, and a forged `line` is refused; one connection from three addresses is one guest |
| AUTH-16 | connect notice | entry and mail queued once per connection |
| ANON-1 | public route rows and inventory | `every_route_is_classified` |
| new AUTH-19: an outside connection reaches one agent, one way, for 30 days or as long as the maker of a fixed token chose, is rechecked at each call, and can approve nothing | sections 5, 6 | below |

Named tests: every kind against every route row; wrong audience for all agent and way pairs; PKCE missing, `plain`, wrong; code replay ends the connection; refresh race, 60 s and older, and both chains used afterwards; level raised, lowered and removed, account made administrator; end date never moves; each step of section 5 of [access.md](access.md) failing alone, on a request, a stream and `still_open`;
unknown and real agent give byte-equal 401, resource document and preview refusal; return-address cases (port, path, user info, `#`, look-alike hosts); client document: private and mixed addresses, redirect, oversize, slow, wrong `client_id`, ChatGPT's shape with `none` only in the list;
page tests at phone and desktop width: signed out, signed in, guest cookie, second step, self-registered, loopback, administrator, visitor, cancel. Tests set policy values themselves and never assert a live value. No test calls a vendor or needs an idle app.

### 12.2 Files and crates

- `crates/modules/outside_agents` (`webagent-outside-agents`): the rules without a database, in `src/{address,client,connection,fixed,request}.rs`.
- `host-storage` there: the tables of section 4 and the live check (`store.rs`, `standing.rs`). `host` there: sign-in, tokens, visitors and lists (`consent.rs`, `clients.rs`, `tokens.rs`, `fixed.rs`, `visitor.rs`, `connections.rs`, `routes.rs`).
- Web: `web/connect/`, `web/components/connected-agents/`, `web/pages/agent/connections/outside-access.js`.

What each release changed: [releases.md](releases.md), rows A1 to A8.
