---
title: "Authoritative record map"
status: living
summary: "Authoritative record map, a part of V3 workflow and storage decision (Phase 0)"
index: false
---

# Authoritative record map

Part of [V3 workflow and storage decision (Phase 0)](../workflow-foundation.md).

Each family has one owner. Cross-plane references are checked in application
code because separate SQLite files cannot enforce cross-file foreign keys.
All persisted sensitive values use the v3-only encryption key; identifiers and
indexes needed for lookup may remain clear. No v2 data or credentials are imported.

| Record family | Authority and current location | Sensitivity | Lifecycle |
| --- | --- | --- | --- |
| Accounts, profiles, role, status, tier assignment | Application; `user_accounts/app_accounts/app_accounts.db` | Private identity and access | Create or revise by administration; retain audit of changes |
| Global shutoff, workflow/tool policy, installation policy and grants | Application; `db/app.db` | Security configuration | Revisioned; recheck at dispatch and recovery |
| Model Catalog (platform roster and keys); each account's own models and keys | `db/models.db`; `user_data/<user>/models.db` (its own data key) | Security configuration and credentials | Revisioned; recheck at dispatch and recovery |
| Provider credentials, machine tokens, auth sessions, encryption key | Secrets interface backed by application documents, the accounts' own file (sign-ins) and `v3/data/encryption.key` | Secret | Never expose through chat, receipts, logs, or migration from v2; rotate/revoke explicitly |
| Agent definition, prompt slots, ability visibility, connections, gate configuration and agent catalog membership | Agent; `agent_data/<agent>/<agent>.db` | Private agent configuration | Revisioned; delete/disable after reference checks |
| Conversation, public chat, run, private interaction, approval, receipt, context checkpoint, attachment, memory, user artifact | User; `user_data/<user>/<user>.db` and bounded workspace/upload storage | Private user content | Owned by one user; preserve ordering and encryption; apply explicit retention |
| Operational events, diagnostics and measurements | Telemetry; existing app/user event streams and runtime logs | Redacted operational metadata | Bounded retention; no credentials, raw tool arguments, or provider payloads |
| Issue tracker features, entries, occurrences and comments | Application; `db/issues.db` (see [issue-reporting.md](../issue-reporting.md)) | Private operational content: the symptoms, evidence and error text a session reported | Append and revise while open; resolved, wontfix and duplicate entries retained with their comments; shared by every session, never per-user |

Current schema declarations and document routing are mapped below. "Canonical"
means the authoritative mutable record; "projection" can be rebuilt from it.
Encrypted content and sensitive metadata follow the sensitivity noted above.

| Table or key family | Plane and authority type | Sensitivity | Lifecycle |
| --- | --- | --- | --- |
| `user_accounts`, `user_profiles`, `account_tiers`, `tier_changes`, `tier_change_counter`, `mail_stage` (mail of an account change until the outbox has it, then a content-free row for a day that the sending limits count) and the sign-in records (`docs` keys `auth:` plus a digest) | App; canonical identity, profile and sign-ins; `account_tiers` is a projection. Reached only through `webagent_accounts::Repository`, on a connection of their own (`StoreCore::accounts_pool`; the one of `user_accounts/app_accounts/app_accounts.db`, see [Account databases](../account-databases.md); no other record may use it) and never in one statement or transaction with other records. Account transactions are its `AccountTransaction`, and every exception is listed with its reason in the `OUTSIDE` list of the guard in `crates/modules/accounts/src/account_rows.rs`. The general record functions refuse sign-in records. The checks that join accounts with an agent's records (`live_access`, `agent_authority`, `resolved_membership` and whether an agent takes visitors of outside agents) read the accounts before and again after those records and start over when they differ, so they never answer from an older account with a newer agent record or the other way round | Private | Revisioned account lifecycle; a sign-in ends at its expiry or when it is revoked |
| `account_index`, `account_groups`, `account_group_due` | App; which group an account belongs to, and the clients' groups with the ID of each one's file ([account-databases.md](../account-databases.md)). `account_groups` is empty until an owner gives an agent its own accounts (`client_accounts.enabled`, off). `account_group_due` names the groups with waiting mail or clean-up and when to look next; the records themselves stay in the group's own file | Private identity metadata | An index entry comes and goes with its account |
| `client_file`, `client_connections`, `client_connection_keys`, `client_identities`, `client_sign_in_refusals` (in the file of a client's group) and `embed_pass` (`db/app.db`) | App; the sign-in from a client's website: which file it was at the last opening (a copy put back switches it off), whether it is on, its keys (sealed), which account belongs to which person there (a keyed digest), why passes were refused, and the credentials in use ([website-sign-in.md](../website-sign-in.md)) | Secret keys; private identity metadata | A key until it is removed; a person's entry goes with the account; refusals 200 rows and 30 days; a credential an hour |
| `agent_memberships` | Agent; canonical caller relationships (tiers live in `config/access/policy.json`). The table of the same name in `db/app.db` is a legacy import source with the first administrator's row; it does not decide access | Private security configuration | Revisioned; changes rotate account generation and recheck running work |
| `agent_directory` | App; canonical agent ID and owner index | Private identity metadata | Add after validated agent storage; check each referenced agent file |
| `agent_deletions` | App; IDs of deleted agents | Operational; no content | Written in the transaction that removes the directory row; kept until the ID is registered again |
| `agent_stops`, `agent_stop_removals` (and the files `db/agent_stops/<agent>`) | App; canonical mark of agents stopped by the safety check, and memberships to remove before they return | Private security state | Set by the check; removed only after a passed full check |
| `started_programs`, `agent_stop_times` | App; programs that completed a start, and when and why each agent was last stopped | Operational; no content | Written by the start; a time outlives the agent's return |
| `agent_names` | App; copy of each agent's last known name, for the page of a stopped agent | Private identity metadata | Written at start, creation, rename and return; deleted with the directory row |
| `agents`, `agent_connections`, `agent_prompts` | Agent; canonical configuration | Private | Revisioned agent lifecycle; nondefault agents use separate validated files |
| `review_outcomes` | Agent; one row per reviewed message for the owner's list ([manager.md](../manager.md)) | Ids of the chat and its account, no message text | Written after the verdict; deleted after the agent's `keep_days` ([manager.md](../manager.md#limits)) |
| `review_usage` | Agent; model calls of its message review per minute and model ([model-usage.md](../model-usage.md#message-review)) | Numbers only, no text and no person | Added with each answered call; kept |
| `prompt_slots` | Agent; legacy compatibility source | Private | Retain for rollback; active reads use `agent_prompts` |
| `chat` | User; canonical accepted publication | Private content | Append once per accepted message |
| `people_messages`, `people_reads` | User (the chat's owner); canonical messages between the people of a shared chat, and how far each has read | Private content, sealed; never read by the agent | The newest `people_messages_kept` per chat; a read mark goes when its person leaves; both go with the chat ([shared-conversations.md](../shared-conversations.md)) |
| `shared_sessions`, `shared_participants`, `shared_invitations`, `shared_invitation_uses` | App; index of chats, who joined, links and their uses | Private; a link's token only as a hash | People, links and uses go with the chat; a link also goes 30 days after its end, when the next one is made |
| `help_alerts` | App; index of the staff members to alert about an open request for help, written only by `webagent_notifications::help_alerts`; the request itself is `shared_help:` in the chat owner's database | Ids and times only; never a name, reason or chat text | Gone when somebody joins or the request ends; deleted with the chat, the agent and either account |
| `staff_chats` | App; list of the chats of others that staff joined, so that a person's chat lists find them; written only by `webagent_notifications::staff_chats` through the relay. Who may be in a chat is decided by the chat's record alone | Ids and the joining time | Gone when they leave or are sent away; deleted with the chat, the agent and either account |
| `interactions` | User; canonical private execution history | Private content | Append by run step; retain for replay |
| `outside_calls` | User; one row per direct tool call of an outside agent (`docs/outside-agents/direct-tools.md` 4.2) | Ids and a digest of the call, no arguments or results | Written with its run in one transaction; deleted after 48 hours (not the newest of a chat, nor of unfinished runs) and with the chat |
| `outside_chat:{digest}` | User; one document per conversation label of an outside agent (`docs/outside-agents/protocols.md` 5) | The id of the chat that holds its direct calls; the label only as a digest | Written with the chat in one transaction; erased with it |
| `deleted_chat_copies`, `deleted_chat_days` | User; the Main Notes copies the clean-up of long-deleted chats erased, and how many went per day | Private, sealed as the originals | Made by the first erase; copies go after `copy_days` (`docs/storage-limits.md`) |
| `run_index` | User; projection of run documents | Private metadata | Update with run; rebuild or verify against it |
| `events` | App or user; operational event stream | Redacted metadata | Append; bounded retention |
| `legacy_event_map` | App or user; mapping of a migration that was removed | Private metadata | No longer read or written |
| `docs`: `manager_review:`, `manager_pending:`, `session:`, `session_mode:`, `session_chat_controls:`, `session_ability_state:`, `run:`, `run_view:`, `attachment:`, `promotion:`, `receipt:session:`, `receipt:message:`, `receipt:run:`, `receipt:approval:`, `receipt:chat_controls:` | User; canonical state and idempotency receipts | Private | Revisioned or immutable by key; user ownership check |
| `docs`: `agent:`, `agent_abilities:` | Agent; compatibility/configuration document | Private | Migrate to typed agent tables when replaced |
| `docs`: all remaining keys, including `workflow_policy`, provider tokens, shutoff, auth, model catalog, `storage:split_migrated`, `storage:access_v1`, and `storage:agent_split_v1` | App; canonical policy, secret, control, or migration marker | Security sensitive or secret | Revisioned, revoked, or versioned by family |

| `docs`: `user_agent_page_preferences:` | User; canonical ordered Agent page favorites | Private UI preference | Revision-fenced writes; caller identity selects user file; retained with account |
| `agent_news` | App; derived entries of the Notifications page about what agents did, written only by `webagent_notifications::agent_news` (rows from the relay's `push.*` rows, text from `webagent-push`) | Title, text and severity are one sealed value; plain columns hold ids, the type and times | Kept 30 days, at most 500 for each person; deleted with the chat, the agent and either account |
| `notification_choices` | App; canonical choices of what a person hears about, written only by `webagent_notifications::choices` | Agent ids, type names and switches only | Deleted with the account |
| `push_device` | App; canonical notification devices, written only by `webagent_notifications::push::store` | Private: push address, browser keys and user-agent text are one sealed value; plain columns hold ids, the address digest, service, times, switches and the sign-in key | Written only while its sign-in record exists (read before the write and again after it); ended right before and again after that sign-in is deleted (Sign Out, Revoke); at most 10 on per person; ended rows kept 30 days, removed ones a day, by the hourly clean-up ([push-notifications.md](../push-notifications.md)) |
| `push_job` | App; derived notification queue, written only by `webagent_notifications::push::jobs` (queued by the notification relay from staged `push.*` rows, which never reach `notification_outbox`) | Ids, times and a fixed result word only; never a title or text | Kept 2 days after it ends; dropped with its device |
| `docs`: `push_server_key` | App; canonical notification signing key | Secret, sealed | Made on first use; replaced only by an administrator's new key |

The `docs` routing is implemented in `Store::pool_for`; new prefixes must be
declared here and routed deliberately. A key without a declared owner must not
be treated as user or agent state merely because the generic app fallback can
store it.

The table declares ownership for both implemented and planned records. Confirm
runtime wiring and migration markers before treating newly added accounts, tiers,
or agent stores as live capabilities. Inline text attachments now use encrypted
`attachment:` user documents and a same-transaction interaction copy. They are
scoped to the owning session, retained with its user history, and never treated
as trusted instructions. Binary attachments, memories, and optional modules
remain planned. For any new table or document, add its owner, authority,
sensitivity, retention, and cross-plane checks here before migration.
