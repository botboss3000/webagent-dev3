---
status: wip
summary: The Designer agent behind the Chat designer's Ask tab. Hidden, private, self-erasing sessions (one per clicked element); designer_propose, designer_read_element and designer_add_picture, which change only the unsaved draft; delivery bound to the person, the designed agent and the request; the 7-day message limit; the config/system/designer.json app setting. Server built, page planned.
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
- a Designer that can use tools beyond its own (`designer_propose`, `designer_read_element`, `designer_add_picture`,
  `list_skills`, `load_skill`, `generate_image`), as for Broker Steward runs.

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
- **`designer_add_picture {svg | attachment_id}`**: keeps one picture with the designed agent and returns its `src`,
  under the same checks (`add_made` in `crates/modules/chat/host/chat_images.rs`).
  - `svg` is text the Designer drew. `attachment_id` must be the person's own attachment in this same hidden session:
    one they sent, or one `generate_image` made there. Files, sizes and counts pass the picker's own rules
    (docs/web-chat-config.md, Background images).
  - Nothing shows the picture until a proposal names it and the person saves. The avatar is not part of the look: the
    person chooses the picture under Profile.
  - The file name comes from the tool call, so a repeated call keeps one file, and it is told from an added picture
    (13th digit 8).
  - Each new one first removes the Designer's pictures that nothing saved shows and that are over 7 days old, then the
    oldest until fewer than 20 stay. One less than a day old is never removed; when 20 of those are unused, the new
    one is refused (409). A picture that is refused as a file removes nothing. Pictures people added are never removed.
  - Where a picture link can be, and what the removal does (`looks` in `chat_images.rs`):

    | Place | Read before removing |
    | --- | --- |
    | The agent's saved look (its `web` record: chat, website widget and its button, every layout) | yes |
    | The agent's avatar | yes |
    | The app's own look (`config/web/chat/*.json` and `styles.json`) | yes |
    | An unsaved draft in an open Chat designer page | no, the server cannot see it: safe for a day, removable after 7 days, or after a day when 20 are unused |
    | A "Save to JSON" look of the app's default agent, waiting for its release | no, as an unsaved draft |
    | A link copied by hand into another agent's look | no |

    There are no other places: a save replaces the record and keeps no earlier version, templates name only the app's
    own files, and settings per member level or per chat hold no pictures.
- **`generate_image`** is allowed besides the Designer's own tools, but the Designer's owner pays for it and new chats
  run without asking. In a hidden session it works only for people who manage the Designer (`may_generate`).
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
