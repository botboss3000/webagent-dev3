---
status: wip
summary: The Designer agent behind the Chat designer's Ask tab. Hidden, private, self-erasing sessions (one per clicked element); designer_propose and designer_read_element, which change only the unsaved draft; delivery bound to the person, the designed agent and the request; the 7-day message limit; the config/system/designer.json app setting. Server built, page planned.
---

# Designer agent

An ordinary agent owned by the administrator and shared with members. It answers requests typed in the Chat
designer's Ask tab (`web/pages/agent/identity/chat-designer/`) about one clicked element of an agent the person
manages (the *designed agent*). It changes only the page's unsaved draft; Save stays with the person.

Status: the server part is built (broker task `designer-server`). The Ask tab, result line, Undo and chips are
**planned** (step 2). Creating the agent, its instructions and its model are step 3.

## App setting

`config/system/designer.json` `{"agent_id": "<id>" | ""}` (descriptor `designer.agent_id`, type `agent_id`, layer
`app`; `crates/modules/configuration/src/designer.rs`).
- Empty: there is no Designer, and `POST /api/v3/designer/sessions` answers 404.
- When set, that agent is used only from the Chat designer:
  - It is listed only for people who manage it: its owner and app administrators.
  - Every other way of starting a session with it is refused with 403 "This agent is used from the Chat designer".
    That covers the sessions route, delegation and start_session tools, Main Chat, widgets and module sessions
    (`prepare_session_for`).
  - A message to it in any session the designer route did not make is refused the same way. That covers share
    links and chats made before it was assigned (`message_admission`).
- Clearing the setting, or pointing it at another agent, makes the former agent ordinary again.

## Hidden sessions

`POST /api/v3/designer/sessions {target_agent, element}` (`crates/modules/chat/host/api/designer.rs`) refuses:
- guests;
- callers who do not manage `target_agent`;
- a Designer that can use tools beyond its own (`designer_propose`, `designer_read_element`, `list_skills`,
  `load_skill`), as for Broker Steward runs.

It then creates a session with the Designer marked `designer_hidden`, with `designer_target`, `designer_element`
and `conversation_privacy: private`. That privacy is fixed whatever the agent's own setting, so its operators,
the administrator included, cannot read the session.
- **Never listed or counted.** `FLAG_HIDDEN` in the session facts, together with module-silent (`UNLISTED`), keeps
  these sessions out of:
  - the sidebar, the session tree, search, the session statistics and the shared-session list;
  - the agent tools (`list_sessions`, `search_sessions`, `read_session`, `message_session`, `watch_sessions`,
    handoff);
  - the reusable draft and the `max_sessions` count.
- **Erased after 24 hours.**
  - The route sets the account's `account_due` kind `hidden_expiry` to the oldest hidden session's 24-hour mark.
  - The every-minute access loop (`src/access_jobs.rs`) visits only due accounts, active or not.
  - `expire_hidden_sessions` (store-host) erases each session as an agent deletion would, then purges its
    tombstone. A failed visit keeps its row, so the next minute retries.
- **Erasing gives no limit back.** Message counters are separate `turn:<agent>:…` docs that erasing never touches.

## Tools (ability Core › Designer, `abilities/Core/designer/`)

- **`designer_propose {patch, summary, chips?}`**
  - Works only in a hidden session. The designed agent comes from the session, never from the arguments.
  - On every call the caller must still manage the designed agent.
  - `patch` is a JSON merge patch over the designed agent's saved `web` look. The saved look plus the patch must
    pass the same validator as a save. That document holds only components and styles, so rights (`controls`),
    prompts, abilities and models cannot be named.
  - It saves nothing. It stores `module_state("designer:<sid>")` with
    `{proposal_id, request_id (the run id), element, actor_id, target_agent, session_id, patch, summary, chips,
    removes, expires_at (+300 s)}`.
  - `removes` lists the actions the change takes away from people. A button missing from every list is in the
    warehouse, and the server then refuses its action (`controls::placed`), so the page must say so in plain words
    before Save, for example "Removed Undo: people can no longer use it".
  - The `controls` component inside web is only the buttons' look and may change. The rights document, also named
    `controls`, is a separate record this tool never writes.
  - Not critical.
- **`designer_read_element {element}`**: another element's base settings and the agent's saved values, under the
  same checks.

## Delivery to the page

The hidden session's snapshot carries `designer_proposal`: the latest unexpired proposal, only when the signed-in
person is its `actor_id`.

The page (planned) applies it only when all of these hold:
- the designed agent is the one open on the page;
- `(session_id, element, request_id)` matches a pending request that was not cancelled;
- the `proposal_id` is new.

The page works out the list of changed parts from the patch itself, not from the model's summary, so a wider change
cannot go unmentioned. A result therefore still lands after the person clicks another element. It is dropped after Cancel and edit,
leaving the page, or switching agents.

## Limits

Each member level has `weekly_turns` (rolling 7 days) beside the 24-hour and 30-day ones (docs/person-limits.md).
The Designer's levels are set to 30 a day and 90 a week, with one run at a time (step 3). Chips are messages and
count. Limits are checked when the message is admitted, before any model call.
