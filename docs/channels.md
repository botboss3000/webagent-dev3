---
status: wip
summary: Messaging apps of an agent (Telegram first) - module, tables, switch; in progress (broker tasks channels-a, b, c)
covers: crates/modules/channels/src/*, crates/modules/channels/host-storage/src/*, config/channels/channels.json
---

# Messaging apps of an agent

> **In progress.** Part a (rules, tables, switch) is built. The webhook, worker, page and approval links are **planned**
> (broker tasks `channels-b`, `channels-c`). Nothing receives or sends until all parts ship and the switch is on.

Whoever manages an agent connects a messaging account (release 1: a Telegram bot) on Connections & Sharing. People write to
the bot, the agent answers there, and the conversation is an ordinary chat of that agent.

## Switch
`config/channels/channels.json`, read live; off in the shipped file. A missing or unreadable file, or a value out of
bounds, means off (`webagent_channels::settings`).

## Module `crates/modules/channels`
- `src/` (`webagent-channels`), no database or network of its own: `settings`, `proof` (the webhook secret is checked
  by its SHA-256, compared without early exit; sender and bot ids are stored only as digests), `update` (Telegram
  updates: private or group, text or other, button presses; bots' own messages ignored), `split` (answers split at
  4,096 characters at paragraph, line or space; at most `max_parts`, the last ends with a line that the rest is in the
  app), `commands` (handled before the agent, never in the chat), `texts` (fixed status lines, ten languages,
  `texts/*.json`, each starting with a mark), `telegram` (getMe, setWebhook, deleteWebhook, sendMessage, leaveChat,
  answerCallbackQuery; no error text carries the token or an address), `pretend` (a pretend Telegram for tests).
- A send ends as taken, not taken (try again), refused, or **unknown**. Unknown (timeout, cut connection, server fault)
  is never sent again. Only a refused address or a failed secure connection counts as never having left.
- `host-storage/`: tables in `app.db`, plain columns ids, states, digests and times; texts, names and addresses sealed.

| Table | Holds |
| --- | --- |
| `channel_connections` | agent, app, state (working/off/attention/removed), unique digest of the bot account, digest of the webhook secret, revision |
| `channel_people` | one row per (connection, sender digest): guest account, visitor/blocked, last message, sealed details |
| `channel_inbox` | one row per delivery, unique (connection, update id): received → admitted → answered/done |
| `channel_outbox` | answer parts, unique (inbox, kind, part): due → sending → sent, else due again, failed or unknown |

Rules: one bot serves one agent; removing keeps senders so the same bot added again by the same agent finds them; a
blocked sender's row stays, so they never become a new visitor; an answer's parts are written in the transaction that
ends its inbox row; a later part waits while an earlier one is due or being sent; at start every `sending` part becomes
`unknown`. Finished rows go after `finished_days`, unblocked senders silent for `visitor_days`, 500 rows a pass.

## Planned (channels-b, channels-c)
Webhook `POST /api/v3/channels/telegram/{id}` (same 404 for every refusal), the worker, guests per sender, admission
into the chat, commands, approval links through the handover page, the Messaging Apps card. Design: the control
project's `work/channels/design-r1.md`.
