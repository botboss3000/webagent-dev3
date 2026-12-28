---
status: wip
summary: The Designer agent behind the Chat designer's message box. Hidden, private, self-erasing sessions (one per clicked element); designer_propose, designer_read_element and designer_add_picture, which change only the unsaved draft; delivery bound to the person, the designed agent and the request; the 7-day message limit; the built-in shared_designer agent and its config/system/designer.json on/off switch and audience (administrators by default, or everyone); the message box by the click (GET /designer with available and matcher, the lock, result line, Undo, chips), the page's settings matcher (sure, unsure, hand over; per-element list; scoring test), Make with AI, a mode per task, the paid picture limit, the shared whole-value merge rule, and no naming, notices or status call for hidden sessions. Server, page and built-in agent built; ships off.
covers: config/system/designer.json, abilities/Core/designer/*, crates/modules/chat/host/api/designer.rs, crates/modules/agents/src/designer.rs, crates/modules/agents/src/designer_setup.md, crates/modules/configuration/src/designer.rs, web/pages/agent/identity/chat-designer/designer-ask.js, web/pages/agent/identity/chat-designer/designer-matcher.js, web/pages/agent/identity/chat-designer/matcher-*.json, web/pages/agent/identity/chat-designer/merge-patch.cases.json, crates/modules/chat/src/merge-patch.cases.json
---

# Designer agent

The built-in agent `shared_designer`, owned by the platform owner (the owner of `shared_default`). It answers requests typed in the Chat
designer's message box (`web/pages/agent/identity/chat-designer/`) about one clicked element of an agent the person
manages (the *designed agent*). It changes only the page's unsaved draft; Save stays with the person.

Status: the server (broker task `designer-server`), the page (broker task `designer-page`) and the built-in agent
(broker task `shared-designer`) are built. It ships switched off; its model is chosen in the app.

## The message box by the click (`designer-ask.js`)

A picked part opens a message box beside the click, on a phone on top of the closed options. It is the chat's own
composer (`ask-composer.js` mounts `chat/composer` with the app's `chat-footer.json`, holding only the field, Send and
Stop), so it looks as the chat's does; Stop replaces Send while a request works. What was done stands above it as
chips: the answer's line (its title names the changed settings), Undo and "Not what I meant" in one row, the follow-ups
in another, each row the shared carousel. Errors, questions and removed buttons are read as a line. A press away from
the chat, a second press on the part or Escape closes it. The session list has none: it has no look to change.

`GET /designer` tells the page `{available, matcher, unlock_seconds}`: whether the Designer is on and the caller is in its
`audience` (App setting below; never a guest), whether the page's settings matcher may run (`matcher`: true for every
signed-in caller who is not a guest, whatever the switch), and how long an element stays locked while it works (15 s).
It names nothing about the agent. The message box shows when either is true; with both false (a guest) or no answer,
the page has the options alone.

## The settings matcher (`designer-matcher.js`)

Every typed request goes to the settings matcher first, in the page: no session, no message review, no model call,
nothing counted. It reads the clicked element's own option list (`designer-model.js` `partOptions`, the list
Options shows) and each option's value now (the draft over the inherited values, Common layer), and answers with
plain rules: colour names and typed hex (kept exactly as typed; named colours are one hex each, `COLOUR_NAMES`, every
"dark X" darker and every "light X" lighter than "X", "dark grey" #444444), numbers with px, %, rem/em, ms or s,
more and less (one step from the value now; no value now, no step), on and off, alignment, named fonts, and choice
values by their names. Each candidate setting gets a score from the words that name it (its label, its
sub-heading and its section). It answers whole requests only:
- **Sure** (one candidate clearly ahead): the change enters the draft exactly like a Designer proposal (same merge,
  result line, Undo), with a "Not what I meant" chip, which undoes it and hands the request over.
- **Unsure**: its best two or three settings as chips (a chip applies that setting) and "Ask the AI designer",
  which hands the request over. A label two sections share (Corner radius under the bubble and under Appearance)
  is sure only when the request names the section; the element's own name names none.
  A request that holds a tone word (accent, muted and the like), or a colour for an option whose own name holds a tone
  ("Accent colour", "Accent line"), is never sure: a chip carries the colour named, never the label's word. A choice
  named only by a word that is also an option's title or sub-heading word ("line", "outline", "box"), or in a request
  with a placement or motion verb, is not sure either.
  A request that names a colour never applies a setting that is not a colour alone, and an option's own value words
  (inherit, auto, theme, muted and the like) beside a colour are never sure.
- **Hand over**: no candidate, or a request that is two changes in one sentence, a comparison, a mood, a picture, a
  question, a reset, a layout (mobile, phone, desktop, tablet, laptop, small, wide, big or narrow screen: the matcher
  writes only the Common layer) or transparency (the opposite of the fill-opacity setting). Make with AI is always a
  hand-over.

A hand-over is the Designer path below while `available` is true. Otherwise the page shows "This change needs the AI
designer, which is not available yet. You can still change it in Options." and keeps the typed text.

The matcher answers alone only for the elements in `MATCHER_ELEMENTS` (designer-matcher.js); every other element
hands every request over. The widget window and the Send button are off the list: their first fresh sets had 2 and 3
wrong applied changes, so they hand over until a new fresh set passes. An element stays on the list only while its fresh sample set passes:
`designer-matcher.test.mjs` runs every `matcher-samples.<element>.json` beside it (requests written apart from the
matcher's rules, each with its expected change, chips or hand-over, option ids mapped to real keys by
`matcher-sample-keys.json`) against that element's real option list built from the shipped config. A wrong applied
change is an applied change other than the expected one (another option, another value, the wrong direction), or any
applied change where chips or a hand-over were expected. Pass: at most one in 40 (floor(n/40)) per listed element;
chips and hand-overs are counted, never wrong. It prints a table per element (n, applied alone, wrong, chips,
hand-over) and also reports the tuning set `matcher-tuning.json` (no pass mark), plus fixed cases for whole-request
refusal, units, inherited values and the colour-name order. It runs in the server's page check.

The person's words come first; the page's description of the element (its options with what each allows and the
draft's current value, the theme it inherits, its container, the other elements and the last three changes) follows
under the app's `[Untrusted page context selected by user]` marker, cut to 8000 characters, the options first.
Each clicked element has its own hidden session, made on its first Send; a session the server erased (404 or 410) is
replaced once. One request runs at a time. While it runs, that element's options, its Content and the canvas
part are locked, and Send is Stop, until the answer or `unlock_seconds`. Leaving the page or switching agents
stops the run; going offline unlocks the element and stops it once back online.

A proposal arrives while its run is still finishing. A follow-up or chip to the same session therefore waits, with
the element shown as working, until that run has ended; sent earlier, it would join that run and never be answered.
A run that does not end within four unlock times gives up with "still finishing" and the typed text kept, and a
cancel during the wait sends nothing, so neither counts a message. Snapshot reads give up after one unlock time.
The message itself is sent once and never again; it gets a full unlock time from when it is sent, and unanswered by
then the page says it could not confirm the request was sent, keeps the text and cancels the request if it arrives. A message the server still queues is watched, not
sent again: the first new run in the session is taken as its answer.

A result enters the draft as one Undo step. Undo puts back only values still as the request set them. If the person
changed a value the result also changes, the result waits ("Ready: …", Apply or Dismiss). Removed
buttons are listed by the server's own rule (`controls::placed`); the cases in
`crates/modules/chat/src/removed-controls.cases.json` are run by both sides (the page reads its own copy beside it; a Rust test keeps the two the same).

**Make with AI** stands beside Upload wherever the Chat designer offers the agent's images, while there is a Designer. It
readies the message box for a picture ("Describe the picture", with what it is for already typed) and sends nothing by itself.
The picture has a session of its own, with the task `picture`; "Change the look instead" goes back to the element's
own. The avatar picker under Identity has no such message box, so it does not offer it.

## Merging a proposal

`designer_propose` and the page lay the patch over the look with the same rule
(`agent_config::merge_design_patch`, `mergePatch` in `designer-ask.js`): RFC 7396 merge, an emptied object
dropped, and a colour value replaced whole only when it changes between "paint nothing" (`{"$none": true}`) and a
light/dark pair. Mixing both is a value Save refuses; changing one colour of a pair keeps the other. The cases in
`crates/modules/chat/src/merge-patch.cases.json` are run by both sides (the page reads its own copy beside it; a Rust test keeps the two the same). The server checks the merge against the saved
look, the page lays it over the draft; Save validates the whole draft again, and a refusal names the setting and
keeps the draft. Save's own merge is unchanged.

Planned: opening the AI designer to agent owners who are not administrators, with the person using it paying, is
described in `docs/roadmap/designer-for-members.md`; its first part, the settings matcher, is built (above).

## App setting

`config/system/designer.json` `{"enabled": true | false}` (descriptor `designer.enabled`, layer `app`;
`crates/modules/configuration/src/designer.rs`). The same file holds the paid picture limits (below). A file still
carrying the retired `agent_id` reads as before, its value ignored.
- `audience` (descriptor `designer.audience`): who may use the Designer while it is on. `"administrators"` (the
  default; a missing, unreadable or unknown value also means administrators, never everyone) or `"everyone"`.
  Under administrators only an active administrator account that is not a test account is let in (the account
  record's role, not managing the designed agent; never a guest, a test account or a test-persona sign-in):
  `GET /designer` answers `available: false` to anyone else, `POST /api/v3/designer/sessions` refuses them with the
  same 404 "Designer unavailable" as when it is off, and a hidden chat they already have stops answering: its
  access, new messages and run slots are refused as an ordinary, passing refusal, so switching back to everyone lets
  a waiting run go on. The decision is made in one place, `designer_audience_admits` in
  `crates/modules/access/src/authority.rs`, which `designer_member_access` (the Member-level grant for hidden chats,
  used by the sessions and designer routes, `chat_access::live_access` and `slot_access`) applies first; the status
  route asks it for the caller's own account. Under everyone the Designer works as described below for every person
  on agents they manage.
- Off (the default): there is no Designer. `POST /api/v3/designer/sessions` answers 404 "Designer unavailable", , and
  a hidden chat of the Designer made while it was on gets plain access at every decision (`chat_access::live_access`):
  nobody but the Designer's own owner and members, as an ordinary refusal, so its runs and the erase pass still settle.
- On: the built-in agent is used only from the Chat designer:
  - It is listed only for people who manage it: its owner and app administrators.
  - Every other way of starting a session with it is refused with 403 "This agent is used from the Chat designer",
    on or off. That covers the sessions route, delegation and start_session tools, Main Chat, widgets and module
    sessions (`prepare_session_for`).
  - A message to it in any session the designer route did not make is refused the same way (`message_admission`).

## The built-in agent

- Made at each start when absent (`ensure_designer_agent`, `crates/modules/agents/host-storage/src/lib.rs`): one
  insert of the agent row with its whole setup (`crates/modules/agents/src/designer.rs`, instructions in
  `designer_setup.md`), then its directory row and the owner's membership. A row left by an earlier start is kept
  and registered. A failure is logged and leaves the Designer unavailable; the app still starts. Nothing ever writes
  over a change made later, its model included.
- It cannot be registered, removed, archived, deleted or stopped through the agent routes (`built_in`), and its
  access cannot be opened: it is private by its id (`membership::private`), so nobody joins it by signing in or as a
  visitor whatever is stored, saving Visitors or the share link is refused, and Members and access says so.
- Who may use it: a person who manages the designed agent gets their own hidden chat. They are let in at the
  Designer's **Member** level (its limits and tools; `designer_member_access`) when all hold, read from the records at
  each decision and never from the run: the chat is hidden, it is a chat of `shared_designer`, its owner is the
  person, and the Designer is on now. Someone else's hidden chat gets ordinary access, which the Designer gives
  nobody but its owner. Only someone with no membership of the Designer at all is lifted: anyone who left, was
  blocked or was removed stays refused. The owner and the Designer's members keep their own level.
- Picture counts are kept per Designer id (`turn:picture/shared_designer:…`), so they start at zero at the change.

## Hidden sessions

`POST /api/v3/designer/sessions {target_agent, element, task?}` (`crates/modules/chat/host/api/designer.rs`) refuses:
- guests;
- callers who do not manage `target_agent`.

The person's chat limit (`max_sessions`) does not apply to these hidden chats with the built-in Designer: they are
bounded by its message limits and the unused-chat erase, and they are not counted towards that limit, so a person whose
ordinary chats fill it can still use the Chat designer (every other way of making a chat keeps the limit).

It then creates a session with the Designer marked `designer_hidden`, with `designer_target`, `designer_element`,
`designer_order` and `conversation_privacy: private`. After making it, the route erases the account's unused hidden
sessions (no message yet), keeping the one just made and the `SPARED_UNUSED` (5) newest others made in the last 120
seconds, whose first message may still be on its way. Newest goes by `designer_order`: milliseconds, strictly
increasing for every session the API makes, so sessions made in the same second or millisecond still have a certain
order. A record made before the field counts as made at the start of its second; equal orders fall back to the id. That privacy is fixed whatever the agent's own setting, so its operators,
the administrator included, cannot read the session.
- **Only the Designer's own tools.** A hidden session decides no tool beyond `DESIGNER_RUN_TOOLS`
  (`designer_propose`, `designer_read_element`, `designer_add_picture`, `list_skills`, `load_skill`,
  `generate_image`; `crates/modules/access/src/authority.rs`). The chat's `live_access` reads the session's mark and
  sets `only_tools`, and the one tool decision that serves discovery, schemas, previews and dispatch then answers Off
  for every other tool before any other rule, so it only narrows: an owner's or a level's Off still holds for these.
  The run loop also refuses any other call of a run marked `designer_hidden` (`designer_tool`,
  `crates/modules/engine/src/tools/dispatch.rs`), whatever an access read says. Other tools on for the agent are left
  out, not refused; session creation logs their names for the owner (`tools_beyond`).
- **Bridge models follow the ordinary rules.** A hidden session's call to a bridge model goes where any other chat
  of that person would: a sandboxed client, or a route its owner acknowledged as running unsandboxed (`may_take` in
  `crates/modules/models/host/harness_bridge.rs`, docs/recovery-policy.md). The Designer-only rule that kept these
  chats off acknowledged routes was removed by user decision on 2026-12-26.
- **One mode per task.** `task` is `element` (also when left out) or `picture`; anything else is refused. The session
  starts in the Designer's mode of that name, set on the agent's Identity page (instructions) and Model page (its
  model; blank is the default). Without that mode it uses the agent's default one, and the server logs it. A mode
  brings no tools, permissions or limits of its own. The agent cannot change it, and message admission does not put
  it back to the default for people who may not choose modes, as it does in other chats.
- **Nothing waits for an approval.** Nobody could answer one here. The route marks the session's mode record
  `unattended`, and `for_execution_mode` then runs a tool set to Require approval, as Auto does, whatever the mode. A
  tool that is off stays off, no tool beyond the Designer's own is decided at all, and the paid picture limit
  holds. Only this route writes the mark; choosing a mode by hand or forking a chat writes a record without it.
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
- **Message review, when switched on.** The agent's "Review incoming messages" (manager gate) judges a person's
  message before any run. The turn is counted when the message is sent; a rejected message stays counted toward the
  daily and weekly limits, and acceptance does not count it twice. A review that failed (`review_error`) gives the
  message back (`review_outcome::uncount`, docs/manager.md), unless a model did answer and that answer was refused,
  unreadable, broken off or not sure: the message itself can cause that, so it stays counted.
  The review's record (`manager_review:<id>`, `manager_pending:<session>`) belongs to the hidden session and is erased
  with it after 24 hours. The judge uses the Message review job of the agent owner's models (its decision model, then its text model); a review that does not name the person is refused (`review_scope`). `review_staff` false spares the
  owner and members added by hand; everyone else is reviewed. The page waits on a held message (`review_id`), then
  watches the accepted run, or shows a plain line when it is rejected and keeps the typed text when the review fails.
  Cancel and leaving the page send the cancel of the id the run would take (`POST /runs/{review_id}/cancel`): while
  the message is held, that withdraws the review (`withdraw_manager_review`, status `cancelled`, no run ever starts);
  a review accepted just before is stopped as its run. Only the sender, or the owner of the store the chat is in, can
  withdraw it; anyone else gets "Run not found".

## Tools (ability Core › Designer, `abilities/Core/designer/`)

- **`designer_propose {patch, summary, chips?}`**
  - Works only in a hidden session. The designed agent comes from the session, never from the arguments.
  - On every call the caller must still manage the designed agent.
  - `patch` is a JSON merge patch over the designed agent's saved `web` look. The saved look plus the patch must
    pass the same validator as a save. That document holds only components and styles, so rights (`controls`),
    prompts, abilities and models cannot be named.
  - An empty patch `{}` is a no-change answer, for when no setting can do what was asked: the page shows only its
    summary as the result line (no Undo, no chips) and unlocks the element. The instructions say to make a best guess
    otherwise.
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
- **`generate_image`** is allowed besides the Designer's own tools, but a hidden
  session runs it without asking, also when it is set to Require approval. There a person who does not manage the Designer has a limited number of requests
  (`may_generate`, "Message and picture limits" below). Who pays for a hidden chat's model calls: `docs/billing.md`. Hidden sessions ask for WebP where the model makes it (OpenAI's GPT image models), so a
  picture stays under `max_image_kb`; other models send their usual format, and a larger file is refused when added.
- **`designer_read_element {element}`**: another element's base settings and the agent's saved values, under the
  same checks.

The Chat designer page saves through `/api/v3/agents/{id}/chat-config/{document}` and `/api/v3/agents/{id}/chat-images`,
which are open to anyone signed in who manages the agent, not only administrators (`src/api/user.rs` router;
`chat_config::managed`); guests and test sign-ins are refused, and the model documents (`model_levels`, `model_backup`)
answer `404` to everyone but an administrator. Reading `welcome` is the exception: anyone admitted to the agent gets
its welcome text (`docs/web-chat-config.md`).

## Delivery to the page

The hidden session's snapshot carries `designer_proposal`: the latest unexpired proposal, only when the signed-in
person is its `actor_id`.

The page applies it only when all of these hold:
- the designed agent is the one open on the page;
- `(session_id, element, request_id)` matches a pending request that was not cancelled;
- the `proposal_id` is new.

The page works out the list of changed parts from the patch itself, not from the model's summary, so a wider change
cannot go unmentioned. A result therefore still lands after the person clicks another element. It is dropped after Cancel and edit,
leaving the page, or switching agents.

The page's test fixture answers from `designer-answers.json`, examples of what `GET /designer`,
`POST /designer/sessions` (made, and each refusal), a message to an erased session and the snapshot's
`designer_proposal` look like; `the_examples_are_what_the_routes_answer` checks them against the real handlers.

## Cost

A hidden session's runs make only the Designer's own model calls. Its first message starts no automatic naming
(`begin_session_naming` and `queue_session_naming` skip `designer_hidden` sessions), and its reply gets no
status, note or suggestions call (`closing_enabled` is false for a run marked `designer_hidden` at admission);
the chips come from `designer_propose`. Its model calls carry no publish tool (`publish_main_message`): the run loop
offers it to no run marked `designer_hidden` (`crates/modules/engine/src/runtime/run.rs`), since nobody reads the
hidden chat. Compaction applies as in any session. The session task list (filing each request as a task, the
turn-end reminders and the task tools) is the Task Progress ability, which the Designer agent's Operator and Member
levels set to off, as they also leave Main Notes off; each run is capped at 6 model steps (level `runtime.max_steps`).
A hidden session
also raises no notification, push, unread count or sound: `stage_notification` and `stage_run_notification` skip it
(`crates/host-core/src/notifications.rs`).

## The Designer's setup

The setup it is made with; an administrator may change it afterwards (except opening its access):

- **Access** (Members and access): private by its id, share link off, conversations private. Its
  only member is its owner. Who may use it from the Chat designer is checked by `live_access` (docs above).
- **Refusals**: a session request refused for being off, a guest, not managing the designed agent, or not being let
  in logs which check refused (`Designer session refused`, `check=…`), never who asked or what they wrote. Reading the
  Designer's tool list is only for a log line: when it fails the session is still made.
- **Tools**: hidden sessions use only its own six (`designer_propose`, `designer_read_element`,
  `designer_add_picture`, `generate_image`, `list_skills`, `load_skill`), whatever else is on for the agent; those
  six must be on. Other tools on are left out and named in the log.
- **Abilities** (Operator and Member levels): Designer always loaded, Image Generation on request, Task Progress
  off (no request filed as a task, no turn-end reminders, no task tools), Main Notes off.
- **Limits** (Member level): 30 messages a day, 90 a week, one run at a time; every level `runtime.max_steps` 6.
  A hidden run that reaches a run limit fails instead of pausing (`limit_status` in
  `crates/modules/engine/src/runtime/run.rs`): nobody can continue it, so the page stops waiting at once and the run's
  status says what happened (the next message would cancel a paused one anyway, `supersede_stopped_runs`). A hidden run
  never waits for a bridge client, an automatic resume or a usage reset either (`model_failure` in
  `crates/modules/engine/src/runtime/failure.rs`): it ends at once. The page waits only while the server's `resumes`
  flag says the run goes on by itself (a component it waits for, a scheduled retry, an app update); any other stop
  shows "The Designer could not finish this; try a simpler request.", never the server's words, with the text kept.
- **Closing message** off. Message visibility stays manual (the publish tool is left out of hidden runs by code).
- **Modes**: `element` (the default) and `picture`, each with its own instructions and optionally its own model.
- **Models**: none in code; the administrator chooses them (a Modes default and a System default; an Image model
  only when paid pictures are chosen).

## Message and picture limits

Each member level has `weekly_turns` (rolling 7 days) beside the 24-hour and 30-day ones (docs/person-limits.md).
The Designer's Member level is set to 30 a day and 90 a week, with one run at a time (step 3); the 91st message in 7
days is refused even with fewer than 30 that day (`the_designers_91st_message_in_a_week_is_refused`). Chips are messages and
count. Limits are checked when the message is admitted, before any model call.

Paid pictures: 3 requests per rolling 24 hours and 9 per 7 days for each person, over all their agents
(`member_pictures_per_day`, `member_pictures_per_week` in `config/system/designer.json`; 0 for none, never unlimited).
People who manage the Designer have no limit. A request counts once it is sent, also when it then fails, since it may
have been paid; drawn SVGs and uploads do not count. Without a usable Image model `generate_image`
answers "No image model is set up; I can draw it as a simple picture instead." and nothing counts. The counter (`turn:picture/<designer>:…` in the person's own
records) is written with the request's receipt and is not part of the chat, so erasing gives nothing back. Each counted
request first deletes that person's picture records older than 31 days.
