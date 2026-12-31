---
status: living
summary: How an agent asks a person for a credential - request_credential and the connect actions that open the credential box themselves
covers: abilities/Core/credentials/tools/request_credential/request_credential.rs, crates/modules/git_hosts/host/git_hosts.rs, abilities/Core/credentials/tools/shared/vault.rs, crates/modules/abilities/host/vault.rs
---

# Credential requests

A credential reaches the caller's own vault only through the private credential box in the
chat; its value is never shown to a model. The box is opened in two ways.

- **`request_credential`** (Credentials & Vault) takes any name, origin, label and create link.
  It is on the `ledger` record rung: every call is recorded in the action ledger with the
  requests it answers, with no Tool guard and no approval. It is on for the Operator level and
  off by default for members and visitors. `check_credential` and `list_vault_keys` stay on for
  every level.
- **An ability's own connect action** opens the box with the name, origin, label and link the
  ability fixes itself, so the agent cannot ask for another site's key with it. Today:
  `cf_account` `connect` (name `cloudflare` or the given `credential`, origin
  `https://api.cloudflare.com`, label "Cloudflare API token", link to the token page) and
  `gh_access` `connect` (name `github` or the given `credential`, origin
  `https://api.github.com`, label "GitHub token", link to the fine-grained token page with
  Contents and Pull requests set to read and write; task widget-r2). Each
  answers `requested: true` with the reason; the agent calls `connect` again once the person
  saved it. Such a tool is on the `ledger` rung too. Code: `vault::open_form`.

The box's save (`crates/modules/abilities/host/vault.rs` `save`) checks the permission of the
tool that opened it (`requested_by` in the box's state, else `request_credential`), so a
connect action works where `request_credential` is off.

A tool whose credential is missing names no tool: its text ends with "If available, use a tool
for the user to provide this credential securely; never ask for it in the chat."
(`vault::MISSING_HINT`), since the tools offered differ by agent and level.

Credentials typed into the chat itself are stopped by the [secret guard](secret-guard.md).
