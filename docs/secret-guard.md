---
status: living
summary: The secret guard - a fixed check (no model) that stops secrets in what people send an agent and masks them in its replies
covers: crates/modules/access/src/secret_guard.rs, web/pages/agent/agent-models/secret-guard.js
---

# Secret guard

A deterministic check on the server, with no model: people should give an agent a credential
only through a credential box (`request_credential`, or an ability's own connect action, see
[credential-requests.md](credential-requests.md)), never as chat text. The rules are in
`crates/modules/access/src/secret_guard.rs`.

## What is checked

Every text a person sends an agent through the chat's send path (`send_message_from` in
`crates/modules/chat/host/api/message_admission.rs`):

- a message typed in the chat box, also in the website widget (it uses the same route);
- a form or choice answer (`POST /sessions/{id}/components/{cid}/answer`, built into a message);
- a message from an outside agent over MCP or A2A (`outside_port.rs`);
- attached text files, inline and uploaded: read and checked before anything changes
  (`upload_texts` in `crates/modules/files/host/api/uploads.rs`, under the same count and
  repeat rules as sending), so a refused message leaves a paused run and a held queue as they
  are; `prepare_message` checks them again (`Prepared::texts`).

The text a person types on a build audit's card is not checked. It goes to the broker, and an auditor's assignment or
message to a builder may quote it.

A text without a match costs no extra lookup. A `/compact` focus is not checked.
Messages the app writes itself are not checked either: the Build Auditor's and Broker Steward's
assignments, an auditor's message to a builder and the request for the Performance tracker's written
summary go through `send_app_message`, to which no route passes text from its request. The only
route that calls it is the administrators' **Write summary**. These messages may quote code, task
titles or, in an auditor's assignment or message to a builder, what the person wrote, and any of these can
look like a written-out password.

## The checks

`PATTERNS` lists each check by name and exact rule, and the agent's Modes & Models page
(`agentView=agent-models`) shows that list in its Secret Guard card: private key blocks, AWS access keys, GitHub, GitLab and Slack
tokens, Stripe keys, AI provider keys (`sk-`), Google API keys, web tokens (JWT), a password
inside a link (`scheme://name:password@host`), and a password or key written out
(`password: ...`, `token=...` and similar, 8 or more characters; values that are plainly
code or placeholders by their shape are left alone: a value starting with `<`, `$`, `{`, `[`,
`your`, `process.env`, `os.` or `env.`, a call such as `z.string()`, `undefined`, or a variable
such as `req.body.password` (or a name without digits, such as `password`) whose last part
names a key; a `$` or bracket inside a value does not
exempt it, and closing punctuation after it is not counted). A key ends
where its allowed characters end, so a full stop or markdown around it does not hide it. Long random strings without
a known shape are not checked.

## Refused, and Send anyway

A match refuses the text with HTTP 422 and stores nothing. The routes for the chat box and for
form answers add `secret_guard`: `step`, `send_anyway`, `found` (the check names) and
`next_override`. Where the person's level allows it, the page offers **Send anyway**:

1. The first Send anyway resends with `secret_override: "first"`. The server refuses again
   with the second warning: the text then stays in the agent's context and in the chat's
   history.
2. The second resends with `secret_override: "confirmed"`. The text is sent as an ordinary
   message, with no mark.

An outside agent never gets Send anyway: its person cannot see the warning.

## Settings

`secret_guard` in the agent's Identity record (`PUT /agents/{id}/identity`, read back on its GET
with the resolved levels and the `patterns`): `enabled` (the whole guard; default on) and
`send_anyway` per built-in level (`operator`, `member`, `visitor`; each default on). A level
counts as the first built-in level among its rungs (`LiveAccess::built_in_level`). Those who
manage the agent change them on the Modes & Models page, in the Secret Guard card below Review
incoming messages; each switch saves at once.

## The agent's replies

Each model reply has every match in its message text replaced by `[hidden secret]` before it
is shown or saved (`mask_secrets` in `crates/modules/engine/src/output.rs`, called in the run
step where the reply arrives), also the text kept when a person stops the reply. There is no
override. The reply's fragments stay on the server while it is written (`run.rs`: only a
final chat row is streamed), so only the finished, masked reply reaches the page. With the guard off (`secret_guard_off` in the ability
controls) nothing is masked. The `text` argument of a `publish_main_message` call is masked too,
because it is published to the chat as an assistant message; other tool call arguments are not changed.
