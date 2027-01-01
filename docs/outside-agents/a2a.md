---
status: current
summary: The A2A 1.0 endpoint of outside agents - card, messages, states, streaming, call-backs
covers: crates/modules/outside_agents/protocols/src/a2a*.rs, crates/modules/outside_agents/protocols/src/callbacks*.rs, crates/modules/outside_agents/host/src/card.rs, crates/web-egress/src/lib.rs
---

# Outside agents over A2A

> **Live.** The [overview](../outside-agents.md) wins where the two differ, and its [release list](releases.md) says what was built when.
> Read [security.md](security.md) before changing any part of this.

Sections 7 and 8 of the protocols part. The words and short paths used here are explained at the top of [protocols.md](protocols.md).

## 7. A2A 1.0

### 7.1 Card
The public card answers without a token. Visitors allowed for A2A (`access.md` section 7, the whole rule): full card. Otherwise a **sign-in card**: name "WebAgent agent", description "Sign in to see this agent's details.", one skill with the same text, the address and the sign-in scheme. An A2A client learns how to sign in only from a card, so a bare 401 would leave most of them stuck.
The sign-in card is the same for every well-formed agent id except for the address itself, also for an id that does not exist, so it tells nothing about any agent. App-wide switch off or a malformed id: 404.
```json
{"name":"<agent name>","description":"<agent description>","version":"<release version>",
 "supportedInterfaces":[{"url":"{origin}/agent/{short name}/a2a","protocolBinding":"JSONRPC","protocolVersion":"1.0"}],
 "capabilities":{"streaming":true,"pushNotifications":true,"extendedAgentCard":true,
  "extensions":[{"uri":"{origin}/agent/extensions/checked-callback/v1","required":false,"description":"Call-back addresses must return a code; see section 8"}]},
 "securitySchemes":{"webagent":{"oauth2SecurityScheme":{"flows":{"authorizationCode":{"authorizationUrl":"...","tokenUrl":"...","refreshUrl":"...","scopes":{"agent":"Use this agent"},"pkceRequired":true}},"oauth2MetadataUrl":"..."}}},
 "securityRequirements":[{"schemes":{"webagent":{"list":["agent"]}}}],
 "defaultInputModes":["text/plain"],"defaultOutputModes":["text/plain"],
 "skills":[{"id":"chat","name":"Ask <agent name>","description":"<agent description>","tags":["chat"]}]}
```
- Name and description come from table `agents` (`crates/modules/storage/host/src/agent_plane.rs:28`). An empty description becomes "An agent on WebAgent."; the card requires one.
- `GetExtendedAgentCard` (token required) returns the full card for this person. Same builder, one flag.
- The address of the extension is only its name; nothing is served there. Its description holds the whole rule, so that a client's author needs no other text.
- The app's outer layer sends the card with no-store. The specification only recommends a cache time, so that layer is not changed.

### 7.2 Methods
Every request: `Content-Type: application/json`; version from header `A2A-Version` or query `A2A-Version`. Missing (which means 0.3) or not `1.0` → `-32009`, saying that only 1.0 is served.

| Method | Behaviour |
| --- | --- |
| `SendMessage` | sections 7.3, 7.4 |
| `SendStreamingMessage`, `SubscribeToTask` | section 7.5 |
| `GetTask` `{id, historyLength?}` | the task |
| `ListTasks` | this line's tasks only, its live ones refreshed first. `pageSize` 1-100, default 50; order `state_at` newest first, then id; `pageToken` = Base64 of the last (`state_at`, id); filters `contextId`, `status`, `statusTimestampAfter`; artifacts only with `includeArtifacts`; result `{tasks,nextPageToken,pageSize,totalSize}`; `nextPageToken` is always there, `""` on the last page |
| `CancelTask` `{id}` | port `stop_run`; returns the cancelled task; already ended → `-32002` |
| `Create`, `Get`, `List`, `DeleteTaskPushNotificationConfig` | section 8.1. `Get` and `Delete` take `{taskId, id}`, `List` takes `{taskId}` and has one page. A task or configuration that is not this line's: `-32001`; a task that has ended takes no new one: `-32004` |
| `GetExtendedAgentCard` | section 7.1 |
| any other | `-32601` |

Task id = ask id. `contextId` = chat id. A task keeps its id when the person's answer starts a second run in the chat: `handover.md`'s `task_view` follows from the first run to the last (section 10.3).

### 7.3 `SendMessage` from start to finish
1. `message.role` must be `ROLE_USER`, `messageId` 1-128 characters, at least one part; else `-32602` with `google.rpc.BadRequest` naming the field.
2. `taskId` given. Unknown to this line → `-32001`. Ended → `-32004`. Different `contextId` → `-32602`. Still live → `-32004`, reason `TASK_BUSY`: "This task takes no further messages. Wait for it, cancel it, or start a new task." (Section 14, deviation 2.)
3. `contextId` given: it must be an A2A chat of this line, else `-32001`, reason `CONTEXT_NOT_FOUND`; a caller's own id is never accepted or replaced. If the chat has live work → `-32004`, reason `CONTEXT_BUSY`, with the live task's id in `taskId` if the live work is an ask, without it if it is the person's own.
4. Inline `configuration.taskPushNotificationConfig`: check the address first (section 8). A failure refuses the whole message; nothing was started.
5. Ask row with `dedupe_key` = `"m:"` + SHA-256(`messageId`), plus the digest of the parts. Same id and same parts → the same task. Same id, other parts → `-32602`. A sender that serves many people must therefore make its message ids unique over all of them, as A2A expects.
6. Person's stop (`-32004`, reason `STOPPED_BY_PERSON`, with the text and link), chat, files (7.6), admission, `run_id`: as section 4.2.
7. `returnImmediately: true` → `{"task":...}` at once. Otherwise wait until the task has ended or needs the person.

**Waiting behind Cloudflare.** The specification says a blocking call MUST wait. After all checks passed, the server sends status 200 and headers, then one space every 15 s, then the JSON object. Leading white space is valid JSON. After 3,600 s (the app's stream limit) it returns the task in its present state.

### 7.4 States

| App | `TASK_STATE_` | `status.message` |
| --- | --- | --- |
| admitted, no run yet (message review), or run `queued` | `SUBMITTED` | none |
| `running`, `ready`, `resuming`, `waiting_gate`, `waiting_external`; `recovery` | `WORKING`; for an uncertain write with the text "The app cannot tell whether an action took effect. The person must look at the chat." | as stated |
| an open waiting request that stops the work: approval, credential, form, site or Git access | `AUTH_REQUIRED` | the text of 6.1 with the link, naming GetTask instead of check_request |
| `completed` with no open waiting request | `COMPLETED` | none; the answer is the artifact |
| `cancelled`; `stopped` with `stopped_by:"user"` | `CANCELED` | "Stopped." |
| `failed`, other `stopped`, `paused` | `FAILED` | the run's public error |
| message review refused it | `REJECTED` | the app's text |

- `INPUT_REQUIRED` is never used: it would invite the outside agent to answer, but forms are for the person. A question the agent asks in plain text is simply its answer; the caller sends the next message with the same `contextId`.
- An ended state is final for the outside agent, even if the person later resumes the run in the app.
- Nothing the caller sends can approve anything. The state change is only information.
- A cancel that cannot stop the work now (a message in review, an unsettled write) returns the task as it stands.
- The link in `status.message` is made when the state is first read, and every read, list and stream shows the same one while it is unused. Once it was opened the text says when, without a link. `GetTask` has no field to ask for a new one, so a read makes a new link once the last one is over its hour, **or was opened at least 5 minutes ago and the request still waits**: the page may be lost, and waiting out the hour would lock the person out. The new link ends the older ones and the open page with them only when it is opened. At most 24 links per request; after that the text says that the person can answer in the chat in the app, and otherwise to cancel and ask again.
- A request that is answered between the look at the work and the making of the link reads as `WORKING`.

### 7.5 Streaming
`text/event-stream`, each `data:` line one JSON-RPC response with the request's id. First `{"task":...}`; then `statusUpdate` for each state change, and while the task waits for the person also for a new link or an opened one (looked at every 15 s); at the end one `artifactUpdate` with the whole answer (`append` false, `lastChunk` true), then `statusUpdate` with the end state, and the stream closes. It stays open during `AUTH_REQUIRED`: A2A section 7.6.1 recommends that when the person acts outside the protocol, although its section 11 speaks of closing at such states. Text is not sent piece by piece in this version.
- Built like `events` (`src/api/chat.rs:140`): one `stream_slot` (32 per person, counted apart from the person's own pages; a blocking call holds one too), a probe each second, a comment line every 15 s, 3,600 s at most, and `still_open` every 3 s. When that check fails the stream ends, without another event.
- `SubscribeToTask` on an ended task → `-32004`. After a lost stream the caller subscribes again and gets the present task first. A lost stream does not cancel anything: the caller has the task id from the first event. (If it was lost before the first event was written, the `messageId` finds the task again.)

### 7.6 Parts and files

| Part received | Handling |
| --- | --- |
| `text` | joined with empty lines to the message; 65,536 bytes in all, as in the app |
| `data` | added to the message as JSON text under "Data from the caller:" |
| `raw` | stored through the existing upload (`crates/modules/files/host/api/uploads.rs:179`) with an upload id of its own, so all type, size, storage and extraction rules apply, then attached to the message (`attachment_ids`). The 2 MB body limit allows about 1.4 MB per message; at most 10 files. A file needs its `mediaType`; one the app does not take is `-32005`. Files of a message that is not taken are removed again |
| `url` | `-32005`: "Send the file's bytes; addresses are not fetched." The app would otherwise fetch any address a stranger names |

Answer: one artifact `{"artifactId":"answer","parts":[...]}`: a text part, then one `raw` part per attached file, up to 1 MB of files together (in `ListTasks` for the whole page). A larger one becomes a text part with its name and size and "available in the app chat". Bytes are read with `attachment_bytes` (`crates/modules/files/host-storage/src/attachments.rs:48`). `acceptedOutputModes` without `text/plain` or `text/*` or `*/*` → `-32005`.
`history` is returned only when `historyLength` > 0, and then holds this task's own message only. The rest of the chat, including what the person typed, is not sent.

### 7.7 Errors
`{"jsonrpc":"2.0","id":...,"error":{"code","message","data":[{"@type":"type.googleapis.com/google.rpc.ErrorInfo","reason","domain":"a2a-protocol.org","metadata":{}}]}}` with HTTP 200, except section 2's refusals and 429. Reasons that are ours use domain `webagent`.

## 8. A2A call-backs

### 8.1 Registering
`CreateTaskPushNotificationConfig` (or inline in a message): `{taskId, id?, url, token, authentication?}`. In this order:
1. The task is this line's and has not ended.
2. `url`: https, port 443, a DNS name, no user name, password or fragment, at most 2,048 characters.
3. `token` is required: `whsec_` followed by Base64 of 24 to 64 bytes, else `-32602` explaining the form. It is the signing key. It is stored sealed and never sent anywhere.
4. At most 5 configurations per task, else `-32004`. At most 5 checks a minute per connection and 10 a minute per target host name over all connections (`login_attempts`). Over: 429.
5. **Code check**, unless this connection already has a checked configuration with the same `url` from the last 24 hours. The server posts, signed like every delivery:
   `{"type":"verification","challenge":"<32 random bytes, base64url>"}`. The address must answer 2xx within 10 s with `{"challenge":"<the same>"}`; compared in constant time; at most 4 KB read. The object must hold nothing else: an address that only repeats what it gets confirms nothing. The credentials of `authentication` are sent with the check, too. This is the verification form of MCP's Events extension (SEP-3415).
6. Ask `still_open` again and store the configuration, unless the task ended meanwhile. Without an `id` it gets one made from the task and the address, so the same request again adds nothing; the same `id` replaces. Result: the configuration with its id. `token` and `authentication.credentials` are left out, here and in Get and List.

With a message, steps 2 to 5 come before anything starts, and step 6 after the admission; a task that ended by then is answered with its end and gets no call-back.

Everything happens inside the request, so there is no "unconfirmed" state to store. Two requests at once for one address may check it twice; harmless.

**Refusal** when the check fails: `-32602`, reason `CALLBACK_NOT_CONFIRMED`, metadata `{"category": connection_refused | timeout | tls_error | address_refused | http_3xx | http_4xx | http_5xx | challenge_failed}`, message: "The call-back address did not return the code. Nothing was registered. Use SendStreamingMessage, SubscribeToTask or GetTask instead." The answer of the address is never repeated: otherwise the check could be used to look around networks.

**A receiver that cannot return the code** (any ready-made A2A receiver today: A2A recommends such a check but gives no format) gets this refusal and has streaming and polling. There is no way round it. Such a receiver may also look for A2A's `X-A2A-Notification-Token` header; that is not sent, because the token is the signing key.

### 8.2 Sending
- One sender loop in the API process (`callbacks_sender::run`, started by `service`). Every 2 s it takes the live asks that have a call-back (at most 200 a pass; a waiting ask every 10 s) and refreshes them (10.3). A change writes the new state and one delivery per configuration in one transaction, whoever saw it first. Waiting for the person is told once for each request to them, so a second request is told, too; a link that runs out later is not, `GetTask` gives the new one.
  Reading the state itself, instead of listening to `notification_outbox`, also catches the changes that are not run events (a credential or form request opened, the next run after an answer), needs no hook in other parts, and is right after a restart or rollback by itself. Without live call-backs it is one indexed query that finds nothing.
- Body: `{"task": <the whole task>}`, content type `application/a2a+json`, built **when sending** from the encrypted store. It holds the final answer and files; nothing of it is stored with the delivery. Before building it, `still_open` is asked: paused, the delivery waits a minute, which counts as no attempt; ended, the configuration and its deliveries are removed.
- **The code is asked for again** before a delivery when the last check is over a day old: a domain can change hands. Without it nothing is sent and the attempt counts as failed.
- Headers: `webhook-id` (`msg_` and random characters, the same on every retry; `msg_verification_` for the code check), and, made new for each attempt, `webhook-timestamp` and `webhook-signature: v1,<Base64 HMAC-SHA256(key, id.timestamp.body)>` with `webagent_accounts::hmac_sha256` (`crates/modules/accounts/src/lib.rs:43`); `Authorization: {scheme} {credentials}` if the configuration has them (A2A requires it).
- Network rules: resolve once (3 s), use only the IPv4 addresses, each must be public (`webagent_platform::egress::public`; a host without one is `address_refused`), connect to exactly those addresses, no proxy, no redirect, 15 s in all, at most 1 KB of the answer read. `https::post` in `webagent-outside-agents-host` is the one such request; the session call-backs (`NOTIF/host/callbacks.rs`) use it as well, and client documents its sibling `https::read`.
- 8 at once, at most 2 to one host name. 2xx = delivered. Otherwise retry after 10, 60, 300, 900, 3,600 s, 6 attempts (`callbacks::retry_at` with `Settings::default()`, `NOTIF/src/callbacks.rs`), then failed. A 410 removes the configuration. One configuration gets its messages one after the other.
- One slow receiver cannot hold others up. If a newer state exists, the older undelivered one of the same configuration is dropped: the body always shows the present state.
