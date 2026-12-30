---
status: living (route registry)
summary: UI routes and acceptance journeys
covers: web/page-catalog.json, web/pages/agent/catalog.json, web/admin/pages/catalog.json, web/shell/legacy-url.js, web/shell/join-link.js, web/pages/join/join.js, web/setup/setup.html
---

# WebAgent v3 UI journeys

- Incoming-message manager: /app?tab=agents&agent=<authorized-agent-id>&agentView=identity. Verify row-click and keyboard expansion, a separate On/Off switch, Acceptance prompt saving while off, administrator-only edits, the Pictures and long files choice (Review them, Refuse them, Allow without review), the Limits rows (default and most shown, a value above the most is marked invalid and refused on save), the Message review text model requirement (else the System default, else the Modes default) and save/reload persistence. In a disposable conversation, submit an accepted and rejected message; verify review badges after reload, exactly one accepted run, no rejected run and no rejected content in later agent context.

These routes belong to the independent v3 application and must use its development origin. Do not use the v2 route registry to navigate v3.

- First-run setup: `/setup.html`. When no v3 admin exists, verify the v2-style Welcome to WebAgent card, username and two password fields. A completed setup redirects to `/app`; revisiting `/setup.html` redirects to `/app` without exposing setup again. The v2 bootstrap-code field is omitted because v3 has independent storage.
- Signed-out open registration: with the installation's access mode set to public registration (open), open `/app` in a browser with no session cookie. The app boots signed out on the onboarding agent's chat with the account panel open; at phone width the sidebar drawer starts open to show its sign-in form, and closing it reaches the chat (a link to a chat starts with the drawer closed). Send one message and verify a guest account is created, the sidebar refreshes to "Guest account" without a reload, and the reply arrives. Then create an account from the same sidebar: sign-up upgrades that guest account in place (same id, no second account), the chat history stays, and the account row shows the new username. With a second guest browser, sign in to an existing account and verify a dialog asks first about leaving the guest's chats and that only its Sign in sends anything. With the access mode restricted, `/app` still shows the full-page sign-in.
- Agents catalog: `/app?tab=agents&agent=shared_default&agentView=config`. Verify the Config directory lists the agent configuration pages; the tab row shows the user's starred pages (favorites list, default `["config"]`), not one tab per directory entry. Both the directory and tabs use `web/pages/agent/catalog.json`. Open each directory link, verify its selected tab and visible panel, and reload to confirm the `agentView` route restores that page. Check the directory in both themes.
- Agents and Artifacts: `/app?tab=agents&agent=shared_default&agentView=artifacts`. Verify the Main Notes and Saved scripts sections stack under their headings at phone and desktop width. In a disposable conversation have the agent call `script_save` with `scope` saved; reload and verify the proposal shows its name, description, params and every step with Approve and Reject. Approve it, verify it moves to the saved list, and from a new conversation of the same agent verify `script_list` shows it with scope saved and `script_run` runs it. Delete it after confirming the prompt. Another user, and the same user's other agents, must not see it. Main Notes topics show Delete topic to managers; it is refused while a timed entry is not done or cancelled. While the agent's Main Notes ability is off, the Main Notes heading stays with the one-line off message "Main Notes is off for this agent. Saved notes are kept and return when the ability is turned on." and no editor or notes are shown. Members who cannot configure the agent can still open this page.
- Agents and Permissions & Actions: `/app?tab=agents&agent=shared_default&agentView=permissions-actions`. Verify the Saved approvals, Actions and Tool use sections stack under their headings at phone and desktop width; after a run ends, Tool use shows its calls, approvals asked and saved approvals used. In a disposable Ask-mode conversation approve a tool call with "Remember this approval" (the card's "Manage saved approvals →" opens this page); reload and verify the entry shows its tool, match, reach and values. Change its reach or match with Save change, then Revoke it after confirming the prompt and verify the next matching call asks again. An entry whose tool permission changed shows Lapsed with Approve again. Another user, administrators included, must not see it. Members who cannot configure the agent can still open this page. While the person's level lets outside agents in, "Connect your assistant" leads the page with one copyable address for each open way.
- Agents and Guest archive (owner): `/app?tab=agents&agent=<owned-agent-id>&agentView=guest-archive`. Verify one group per guest with its chat count and delete-for-good date, the archive space line, Open (messages as plain text with Guest/Agent and attachment names marked not kept, Show more past 50, Back), Download (a Markdown file) and Delete / Delete all that ask once more, at phone width (stacked cards, 44 px buttons) and desktop. Another account, Operators and administrators see none of the owner's archives.
- Agents and Identity: `/app?tab=agents&agent=shared_default&agentView=identity`. Verify there is no Context compaction category (compaction is on the Models page), save a profile change and reload to confirm persistence. A nonmanager can read the values but cannot save them. Chat modes are on the Models page.
- Agents and Members and access: `/app?tab=agents&agent=<disposable-agent-id>&agentView=members` (`#/agents/<agent>/members`; the former `agentView=identity&identitySection=member-access` opens it too). Verify seven rows with their current state (Who can use this agent, Help requests and chats, People, Member levels, Limits, Conversation privacy, Actions) at phone and desktop width; choose Visitors and back to Registered, and check that the Visitor level's fields are greyed with an explanation under Registered, the link row says when it matters, a level limit and New guests per day survive a reload, and the built-in Designer shows Private with no choice.
- Agents and Models: `/app?tab=agents&agent=<authorized-agent-id>&agentView=agent-models`. Models consumes the selected Agents route context; it has no local agent selector or Create agent controls. Verify compact saved rows, add/advanced controls, searchable provider dropdown, inline display-name editor, the assign-only ★ Modes default and ⚙ System default marks (a default is moved by marking another model, never unchecked), the chat modes (Default mode picks the one new chats start in; open one to edit its name, description, instructions, per-turn label and guidance; Add a mode; Remove on an added one; all wait in the save pill), the Compaction and System pickers (Session naming, Critical tool guard, Message review (decision model and text model), Voice, Dictation, Image generation; Compaction shows its size warning), roster ordering and each model's ordered aliases (at most seven). For managers every roster and compaction edit saves to the shared draft: while the draft differs from the published setup the pill at the bottom right, which names the member level, widens to hold Save (publishes) with the number of changes and a chevron; that opens the list above it (each change with an undo, Reset all asks twice, and the problems that block Save, which also turn the number red), and leaving the page asks first. The administrator Model Catalog uses the same pill (without a level) and autosaved draft; an opened catalog row shows its Context section and Default effort, the values every agent that adds the model starts from, and its token ceiling is the most any agent may set for it (an agent row shows inherited values as "(catalog)"). The owner's model names, capabilities and bridge computer are draft details too (a model shared with other agents says so in its line of that list), and a new API key for a published model waits as a pending key ("API key replaced for X", value never shown) until Save; keys for unpublished models, sign-ins and bridge pairing apply at once. The Context compaction card sits between the usage chart and Models; an opened row shows its Compaction limits with the defaults as placeholders. Reload after saves; reset test drafts. Connection credentials and authorization remain owner-only. Modes default and System default runtime workflows are supported; other role workflows and unsupported reference features remain pending.
- Agents and Abilities: /app?tab=agents&agent=shared_default&agentView=abilities.
  - The context chart heads the page, straight on it: a pie with its legend in one panel beside it, following the open group or ability; its More button switches to a stacked bar per ability group. With nothing switched on it is not shown.
  - Under it stand the search field, the Prompts row and the ability groups; an open row's page takes the place of everything under the search. Prompts opens to New prompt slot, then each prompt; a new prompt waits for Save.
  - Every change waits as a draft: what changed is marked, and the save pill counts it until Save or Reset all.
  - Verify the grouped compact ability rows, expandable skill/tool bodies, and on/off switches.
  - A connected service with no working code yet (an entry of the Commerce, Communication, CRM, Developer, Payments, Productivity or Social group that is pending or placeholder, not installed and has no runnable tool; for example Stripe, Google or HubSpot) reads "Not available yet" under its name and on its page, here and on the administrator's Ability configuration page, and its switch cannot be turned on (one already on can still be turned off). Other groups' entries are never marked this way: System entries such as Resume Runs at Startup are run by the engine itself.
  - An ability's switch saves the selected capability level's availability; abilities without a manifest default start off, so enable Codebase Admin on the selected level and check it is callable.
  - Skill and tool rows keep their Off/Discoverable/Visible menus; the other Administrator tool rows show Pending port or Unavailable in v3. Save one ability, skill, or tool mode and reload to confirm persistence. In the same tool Permission/Visibility menu, verify Execution radios (Foreground, Background, Model chooses), end-of-run radios (Stop, Silent (notify only), Wake (read-only)), and the numeric maximum-concurrency field. Save supported choices and reload the exact route to verify persistence and exactly one selected radio per section.
  - Verify background/model and silent/wake are disabled with reasons for unsupported tools; concurrency follows the catalog's max_supported_concurrency, not background capability: vetted background reads default to 4, foreground-only concurrent tools default to 1 but permit up to 4, and serial-only tools show a disabled field fixed at 1.
  - Verify stale-revision feedback and read-only previews cannot overwrite settings.
  - For a disposable background-read fixture, verify completion notification appears in the existing chat UI: Silent posts a user note without starting an agent loop and delivers leftover result evidence on the next user turn; Wake permits a read-only continuation.
  - Stop and background_calls_cancel request cancellation and stop result acceptance, but do not guarantee immediate termination of native or thread-backed reads or undo effects; workers may still wind down. Background mutations are unsupported.
  - In the save pill's level picker (Models, Abilities and the Chat designer, shown there also while nothing is changed), an agent that takes no visitors (in the app or through its website widget) shows Visitor greyed: press it and verify that the level stays, the reason shows beside the picker, and its link opens the agent's Members page.
- App Ability configuration: `/app#/admin/ability-configuration`. As an administrator, change a tool's setting and a guidance text without saving. Verify the save pill counts them, that its chevron lists each in plain words (a setting with its old and new value, a text as lines added and removed) with an undo of its own, that Reset all drops them, and that nothing is sent before Save; check phone and desktop width.
- App catalog: `/app?tab=app&appView=config`. The App directory uses the shared page tab renderer. Verify starring File Manager adds its tab, unstarring removes it, and favorites and order survive reload; check keyboard Alt+Arrow reordering and hold-to-drag.
- App Settings: `/app?tab=app&appView=settings`. As an administrator, verify the encryption toggle reflects the saved policy. Change it, reload, verify persistence and a subsequent admin record write, then restore the original value. Existing records are not converted. A nonadministrator must not access the setting API or page.
- App File Manager: `/app?tab=app&appView=files`. As an administrator, verify the live development checkout tree, open and save a disposable file, and reload to confirm editor tabs and contents persist. Open Git Control, select a disposable nested repository, inspect status, a commit graph and commit detail, then exercise a local commit in that repository. Verify invalid paths and unauthenticated requests fail, and check the dark and light themes plus a narrow viewport. Production release controls are outside this v3 page.
- Builds: `/app?tab=builds`, optionally with `&job_id=<known-v3-build-job-id>` or `&task_id=<broker-task-id>` (opens that task's card). As an administrator, verify every full-width job card contains its status flag, phase history, Rust test result, current container health, and milestone times. Reload the exact URL and confirm the linked job is highlighted. Nonadministrators must not see the Builds main-page navigation or receive the job feed.
- Builds, task IDs: `/app?tab=builds`. As an administrator, open a waiting build's card and verify its strip reads `<task ID> (waiting)`, or `(held)` with the holding task named when a broker update holds it, its chip shows the task ID and the time, and a task ID in any text (a wait reason, a board note) is a link followed by its session in brackets that opens that task's card. A session of this app opens its chat, a Claude Code session opens on claude.ai when its task records the address, and any other is plain text. Check phone and desktop width.
- Builds, a task at rest: `/app?tab=builds&task_id=<broker-task-id>`. As an administrator, open an open task without a running job and verify its card says where it stands (draft, ready, broker update, live but not committed, failed), its kind of build, session, changed files and jobs, that its chip stands in one lane only, and that only a live release is green. Check phone and desktop width.
- Builds, a release in audit: `#/admin/builds`. As an administrator, with a release parked for its build audit, verify its yellow chip in its lane shows the time left, that its card counts down to its deadline and says what happens then, and that **+5 min** adds five minutes (`POST /api/v3/admin/builds/{job_id}/extend-park`) until 60 minutes after parking, after which it is refused. It shows nowhere else on the page. Check phone and desktop width.
- Builds, Auditors: `/app?tab=builds`, section **Auditors** (collapsed). Its heading shows the count of the two entries that are on and the saved build-audit choice. One **Build Auditor** dropdown with **Off**, **Report only** and **Blocking** below it, then the Broker Steward. Choosing None allows only Off; Off keeps the agent after Save and reload. Check at phone and desktop width.
- Performance tracker: `#/admin/performance` (sidebar **Performance tracker**). As an administrator, verify the window menu (Last 7, 30, 90 or 365 days) reloads the tiles and tables and that the choice survives a reload. The sections **Report-only results** and **Blocking audits** show numbers, or "Not measured" when the broker sent none. **Write summary** starts a chat with an assigned auditor agent (also in Report only) and shows "The summary is being written…" until it arrives, then the text and **Open the summary chat**; with no auditor assigned it shows the refusal. Nonadministrators must not reach the page or its API.
- Plans: `#/plans` (sidebar **Plans**). Verify Free and Plus show the limits of `GET /api/v3/plans`, the slider highlights the plan that covers the number and a tapped card moves the slider, with the cards staying in place. Plus is $20 a month. On `/`, See plan details opens this page, also for a visitor who is not signed in (on a phone with the sidebar drawer closed). Pro is tagged Proposed; its button and the top-ups' say "Not on sale yet". Compare Pricing on `/`: the same plans. Check a guest, phone and desktop width, and both themes. See `docs/plans-page.md`.
- Chat style templates: `#/new-agent`, then Agents → the new agent → Identity → Profile. Verify the Create agent page's **Chat style** row (No template preselected, WebAgent default, saved looks) and that a saved template becomes the new agent's chat look. In Identity → Profile, verify **Chat style template** asks for confirmation, replaces the whole look, and returns to "Choose a template…". See `docs/agent-chat-templates.md`.
- Chat Sessions switcher: in a chat that started a sub agent (or a builder chat with build audit chats), open Chat options → **Sessions**. Verify it lists Main session, each Sub-agent and the audit chats with their state, that one tap opens that session with it marked current, and that sub-agent sessions are absent from the session list. See `docs/web-chat-config.md` "Session sections and the Sessions switcher".
- Account: `/app?tab=account`. Verify the account row at the bottom of the sidebar opens Manage account with one row per setting, each showing its current state: You (Profile, Password and Authentication, Time zone), Account (Plan, My models, and Connected agents while outside agents are switched on or one is connected), Devices (Signed-in browsers, Notifications, Linked browsers). A row opens in place and closes the one that was open. Profile holds the display name, username and email with one Save, and asks for the current password only once the username or email is changed. The authenticator is a switch beside the password; how long a new sign-in lasts is under Signed-in browsers and saves at once. Changing the password signs out every browser. Plan shows the tier and, only while billing is configured, allowance, credit, renewal and what can be bought (Buy credits opens the amounts); without a connection it says "Billing is unavailable right now." and has no buttons. Connected agents lists the outside agents with Cancel, and Create a token shows a new token once (`docs/outside-agents/tokens.md`). Reload preserves the account view. As a guest, Account starts with the sidebar's sign-in form, opened on Create account; Time zone and Plan can be read but not changed, and Profile, Password and Authentication and My models are not shown.
- Chat: `/app?tab=agents&agent=shared_default`. Verify the v2 split shell and chat composer. Select the intended agent before creating a conversation; new conversation requests must carry that agent ID. Connect its own fresh ChatGPT subscription, send a bounded message, and reload the `session_id` route. Verify the conversation remains bound to its original agent even when the configuration-page agent selection changes. The default-agent connection is never inherited by a new agent. In the composer type `- item` and `1. item` and verify they become `• item` and `1. item`, Enter continues or exits the list (and follows `list_enter` when it is `send`), Backspace right after the marker removes it, pasted markers stay as pasted, and a sent message stores `- ` bullet lines that show as `• ` in a user bubble and in the composer after undo. Verify user and agent bubbles, the wiki article editor and read-only rich-text fields show the centered-dot bullet with the shared hanging indent, and a user bubble renders Markdown (bold, lists, code block with Copy) without maths typesetting. See `docs/web-chat-config.md` "Lists and Markdown formatting".
- Invitation link: `/app#/join/<token>` (an older `/app?chat_invite=<token>` opens the same page; never write a token down). Make the link in the Share panel of a disposable chat. Verify the page shows before the app does, names who invites and the agent, says whether the whole chat or only the part from joining will be seen, and that the token is gone from the address. Signed in: Join chat opens the chat. Signed out: a name with Continue as guest, where the agent takes guests, or Sign in, after which the same page is back. Open the used link again as another person: "This link doesn't work any more" with Go to WebAgent. Check phone and desktop width.
- Share and People: `/app?session_id=<known-v3-session-id>`, in a chat of an agent that allows sharing. As the owner, Share in the header opens the choices (one person or a group, the whole chat or from joining, how long), Create link, the open links with Copy link and Turn off, and "Joined people can invite too". Once somebody joined, People appears with a count of unread messages: verify a message written there shows for the other person and starts no agent reply, that Remove asks first, and that a joined person has Leave chat instead and lands on All sessions. See `docs/shared-conversations.md`.
- Request help and staff: `/app?session_id=<known-v3-session-id>` as the chat's owner, on a disposable agent with "Enable Request help" on, and as a second account that is its owner or Operator. As the owner, verify the line about the team shows for 2 seconds when the chat opens; Request help opens the panel, and after asking the button reads "Help asked". As staff: the request is on the Notifications page and in Members and access → Help requests and chats; opening the chat asks "Join …'s chat with …?" and "Not now" changes nothing; after Join chat the owner sees "… from the team joined." and the button reads "Staff joined". A changing tool staff ask for waits for the chat's owner, and staff see its buttons greyed out. Remove in the People panel takes the whole team out, and the chat's address answers staff that it isn't available. In a private chat the button reads "Open this chat and request help", and Close request takes staff out again. Check phone (three header buttons in one row) and desktop width. See `docs/shared-conversations.md`, "Staff in a chat".
- Sharing in a website's chat: the fixture website of "Chat widget" below, on a disposable agent with both sharing switches on. After the visitor's first message, Share and Request help show in the header in one row, and the line about the team shows for 2 seconds, once per visit. Create a link and open it in another browser: it leads to the app's join page. After joining, People appears in the widget; a message each way arrives and starts no agent reply. Ask for help, let staff join from the app, verify "… joined." in the widget, then Remove in the People panel takes staff out. With the window closed, verify that no request for sharing goes out until it opens. Check phone and desktop width. See `docs/shared-conversations.md`, "In a website's chat".
- Existing conversation: `/app?session_id=<known-v3-session-id>`. Derive the identifier from the v3 API or conversation selector. Navigate directly; verify the selected conversation, its history, and the same query parameter after reload. `session_id` is the one carrier of the open chat at every width: on a phone (800 px or narrower) the link opens the chat page (`#/chat`), on desktop the chat column beside the session list (a `#/chat` hash shows the list there); a link that also names a page (for example `?tab=builds&session_id=…`) shows that page with the chat one tap away on a phone.
- A chat that waits for its payer's plan or balance: `/app?session_id=<chat of a disposable Free owner's agent>`. With the owner's catalog models switched off as administrator (Accounts), start a run and verify the Paused notice says why to that owner and only "This agent can't reply right now. Please try again later." to a member, offers Resume (and Stop to the chat's owner and the person whose run it is) without "write a new message", and that the chat continues once, within about a minute, after they are switched on again. While billing is connected and charging, an owner whose credit is used up and who can buy some also sees **Add credit** beside Resume and on a refused message; it opens `/app?tab=account`.
- Context panel: `/app?session_id=<known-v3-session-id>`. Open the context usage strip. Verify the last dispatched byte breakdown and paused-run reason. As administrator, change a context budget in the settings form, save, reload, and confirm the saved value; restore the original value afterward. Nonadministrators see the measurements without the settings form.
- Provider and policies: `/app?tab=agents&agent=shared_default`. The Model page shows ChatGPT subscription status and verification code. Initiating provider authorization must show a verification link and user code; completing it requires the user's account authorization.
- Approval: open the exact conversation route for a run waiting for approval. Verify the tool name and complete arguments, then approve or deny the known development fixture. Reload while waiting to verify the gate persists.
- Recovery: open the exact conversation route for a deliberately interrupted fixture. Verify the uncertain outcome warning and Accept known result, Authorize retry, and Abandon run controls. Never retry an unknown external effect without reconciling it.
- Shutoff: activate shutoff on a development fixture. Verify send is disabled and controls remain accessible. After backend restart, verify shutoff remains active. Clearing it must leave stopped runs waiting for explicit resume.
- Themes and mobile: exercise chat and expanded control panels in both themes and a narrow viewport. Verify the v2-style mobile navigation opens Agents and Manage account, the Chat control shows the full chat panel, and the main panel fills the viewport when selected. Switching between the main panel and the chat carries both cards as one strip with a 20 px gap between them: the card leaving shrinks and dims toward the black backdrop while the card arriving grows back to full, and each card's rounded corners reveal the manifest theme colour (`theme_color`); the session sidebar opens inside the active view's corners on both (25 px on the panel, the shown agent's chat card radius on the chat). From either full mobile panel, start within the top 50 CSS pixels of the viewport (the `app_ui.pull_to_refresh.start_zone_px` default) and pull down and verify the fixed circular refresh indicator appears; release after half the screen height to reload, or after 85% to clear browser data and sign out before a cache-busting reload. Verify starts at 50px arm refresh and starts at 51px or farther down do not show an indicator or prevent scrolling, including at panel scrollTop zero. Verify the engaged blue or red ring rotates until navigation begins; reduced-motion preferences keep it still. Verify the compact chat header places New conversation beside the conversation selector and the run cards above the composer. Verify text, borders, composer, approval arguments, and recovery actions remain legible and reachable.

Capture the final URL and visible checkpoint. Browser mutations must remain scoped to v3 development fixtures; do not access production or import v2 session data.

## Selection acceptance status

The selection table module was imported and exercised in a detached DOM against a mocked API (primary assignment, separate backup records, reorder, unlink without delete, agent switch). This is not live acceptance. The combined Rust snapshot must pass its build/tests and be explicitly authorized for development deployment before the authenticated journey above. Capture both themes and mobile, verify reload persistence and failure feedback, and share a final screenshot. Do not authorize a provider account on behalf of the user or copy v2 credentials.

- DeepSeek: `/app?tab=agents&agent=shared_default&agentView=agent-models`. Open Add model connection, choose DeepSeek, verify `deepseek-flash` and `deepseek-v4-pro` suggestions, create a disposable connection, and expand it. Verify DeepSeek provider metadata and masked API-key control, with no ChatGPT authorization button. Check invalid-key feedback and persisted connection after reload, both themes and narrow layout. Key-save confirmation means encrypted storage only; a paid live-provider request requires a user-supplied key and separate bounded workload.
- DeepSeek live tool loop (API journey, development session): with the session model set to a connected DeepSeek model at the default thinking effort, send one message that makes the agent call a tool (the task gate files the user request before the first tool call, so a `task_list_read` server row joins the history mid-loop). The second model call must succeed and publish a reply — this exercises reasoning replay on server-added rows, which DeepSeek's thinking mode requires on every assistant message.

## Models reference UI adaptation — partial acceptance, 2026-10-03

Source changes: `ui/main-panel/agents/pages/model-table.js`,
`ui/shared/model-row-ordering.js` and `ui/shell/app.css` (legacy form styles scoped
away from the reference-style mount). No Rust changes or service recreation were
performed for this adaptation. Unrelated checkout edits were preserved.

Authenticated server-browser checks at `https://dev.webagent.live` used the
existing disposable agent `agent-523bff26b77d25c5c61b2bb2f47f2498`.
Model creation, Standard assignment, inline rename, keyboard roster ordering,
backup linking and unlinking were exercised; rename, order, role and linked
backup survived reload. Unlink retained the backup model and connection.
Empty DeepSeek key submission visibly returned
“Invalid API key: use 8–512 printable non-space characters”. No credentials
were supplied and no provider workload was executed.
The final dropdown edit was checked after navigation: open and Escape-close
both succeeded on an authenticated page at `agentView=agent-models&verify=lifecycle-final`.

Synthetic pointer ordering also survived reload at `verify=pointer-persist`;
this does not establish physical touch-device behavior.

This is not full reference-file parity or complete acceptance.
Detached browser checks additionally verified view-only role disabling, hidden
add controls, absent owner-only credentials, mount clearing on destroy, and a
delayed reload resolving after destroy without repopulating the mount. These
mocked checks are not live cross-account authorization acceptance.

Mobile layout, both-theme visual comparison,
live read-only/ownership regression journeys remain to be verified.
A read-only authenticated session API check confirmed the open conversation
`f4eaf62b-a242-440c-8bb0-f946101a2db5` remained bound to `shared_default`
while Models configured the disposable agent. This is a pinning regression
observation, not a provider execution test. Reference files are retained: discovery, usage/pricing,
account defaults, credential library, extra providers/endpoints and prompt
injections remain unported. Do not remove partially adapted reference files.

Final CSS navigation at `verify=css-final` displayed expanded model details
with no horizontal overflow at the desktop viewport. Post-change light-theme
roster assertion at `verify=closeout-2` also had no horizontal overflow.
Screenshots were captured; full visual reference comparison and mobile
acceptance remain open.


## Actual reference Models renderer — 2026-10-03

`v3/ui/main-panel/agents/pages/model-table.js` now mounts the actual reference
`ui/shared/js/model-table.js` and standalone model analytics component from
`v3/v2_ref`, copied into `v3/ui/shared/models/`. It does not use the former
reconstructed v3 renderer. Reference app3 styles and required helper functions
are included locally. The v3-only adapter translates scoped catalog records and
role appointments; no v2 API fallback is allowed. Unknown/shared records stay
in catalog snapshots, writes retain revision fences, row removal only unlinks
from this agent, and existing per-role backup candidates are retained.

Pending UI remains present with `NEED BACKEND CONTRACT`: entitled catalog,
discovery/provider presets, custom transports/base URLs, usage/analytics/reset,
metadata/reference pricing, account defaults and named credential libraries.
Discovery is not simulated; supported providers
allow manually entered upstream model IDs. Each agent model's Aliases line
(dropdown, +, up/down, remove) edits that model's ordered backups. Named credential library
operations remain pending. Selecting ChatGPT Subscription issues the
verification code immediately; Reset cancels that connection's pending flow.
The picker previews the four public GPT-6 choices before authorization and
replaces them with the connected account's visible catalog after authorization.
The preview does not establish account entitlement. Credential writes and
authorization are connection-owner-only. Reference files remain in
v2_ref because these backend-dependent features have not completed migration.

Observed authenticated journey on https://dev.webagent.live:
`/app?tab=agents&agent=agent-523bff26b77d25c5c61b2bb2f47f2498&agentView=agent-models`
(the existing Models UI port verification fixture). After the final source edit,
reloaded, opened the original roles menu, assigned System, reloaded again and
asserted Standard and System were displayed on the first saved row. The original
inline rename editor had saved `Actual reference port verified`, also retained
after reload. Expanded details showed adjacent pending markers for pricing,
account defaults and aliases. Resource
entries showed zero /api/v1 or /admin/settings requests. A final screenshot was
captured at 18:14:46 UTC. Default-agent credentials and provider workloads were
not changed or executed.

Mock adapter checks (not live authorization tests): existing backup candidates
survived a roster save; a freshly loaded read-only adapter rejected the write
with zero PUT calls. Browser module loading and git diff --check passed. Node
was absent, so no Node CLI syntax/test command ran. Provider authorization/key
rotation, physical drag gestures, mobile layout and both-theme regression checks
are not established by this journey and remain follow-up verification. No Rust,
schema, service restart or image deployment was performed by this UI port.

## Session dropdown batch archive — 2026-10-03

Route: `/app?session_id=<disposable-v3-session-id>` on the independent development
origin. Open the conversation selector, enable checkbox mode, and select empty
fixtures using a row click, row Enter/Space, or the checkbox button. Selection
must leave the active conversation and read cursors unchanged. The first
Archive selected click arms confirmation for three seconds; the second starts
the batch. Busy controls prevent duplicate submission. Each selected conversation
uses the existing cookie/CSRF, ownership and revision-fenced Rust
`POST /sessions/{id}/archive` contract (`DELETE /sessions/{id}` is now permanent
deletion of an archived session).
A batch is not atomic: successful rows leave the selection; failed rows stay
selected with explicit feedback and their unchanged request receipts for retry.
Closing the dropdown clears checkbox mode when no batch is running. Teardown
must stop starting further writes and suppress late panel callbacks; it cannot
undo a write already accepted by Rust.

Live server-browser acceptance selected two newly created empty fixtures with
row click and Enter, preserved the active conversation, verified the first
confirmation click made no lifecycle change, and then observed both fixtures
archived (then called recycled) with read cursors zero and the notice, now
“Archived 2 of 2 selected sessions.” Isolated real-adapter/mock-client checks verified partial-failure
selection retention, no duplicate retry of successful rows, and reuse of the
failed request receipt. These isolated checks are not live authorization tests.
Full dropdown port acceptance remains open for hidden-session and custom-order
contracts, family grouping, both-theme/narrow-layout regression, and active
container configuration provenance. Reference functions remain pending in
`v3/v2_ref` because their containing UI port is incomplete.

- Chat configurator: /app?identitySection=chat-configurator#/agents/<agent>/identity (Agents → agent → Identity → Chat configurator). Verify Open chat shows the sample with the Preview label (phone: the chat page with the swipe slide), that a row edit repaints the sample and adds to the save pill without saving, that Chat options in the sample offers Back to settings and Show a panel (each panel appears with its message), that Open widget shows the launcher and window, and that Reset brings back the saved look. Check at phone and desktop width.
- App All Settings: /app?tab=app&appView=all-settings (Config directory → All Settings), and an agent's Identity → Chat configurator (its rows edit a draft saved by the save pill). Verify the category list (one per settings file, chat split by surface), that Advanced lists every editable config file, that each row's control fits its type (switch, dropdown, stepper with unit, px/% width, text), that a change saves with the spinner and check and survives a reload, and that "bigger chat text" in the search box opens the Chat category with the font size row highlighted. Check at phone and desktop width.
- App Functions: /app?tab=app&appView=functions. Verify saved concurrency in
  the clickable summary, expanded settings, save/reload persistence and restart
  notice. Blank or zero means unlimited concurrency. Nonadmins cannot access it.

- Chat widget: `/app?session_id=<disposable-v3-session-id>`. Float the active panel, retain its draft and attachments, move/resize with grip keys or pointer, Minimize/Restore, Close/reopen and Dock. Verify the same conversation and exactly one stream/reply. Check light/dark and narrow viewport. On `/app?tab=agents&agent=<authorized-fixture-agent>&agentView=identity`, expand Website chat widget and save an exact disposable host origin; verify settings reload and revision conflict. Load the fixture website with the documented loader and verify scoped guest/sign-in and host-command chat. Direct iframe route: `/embed/<authorized-fixture-agent>?origin=<encoded-configured-origin>`. Check popup Connect review (opened from the widget; `/app?embed_auth=connect` opened directly shows only the hint to start from the website's chat), blocked third-party cookies, disallowed origin/CSP, hidden read cursor, approval/recovery and close during a running turn. Restore fixture embed configuration afterward.

- Sessions: `/app?tab=agents&agentScope=sessions&agentView=sessions`. Verify the Sessions entry, common-only Sessions navigation, bounded vertical wheel/touch scrolling and the page-docked V2 footer (visible before and after scrolling to the last row), across-agent caller-owned rows, active/archived/all views, title/content search with continuation, sortable/resizable reference columns, selection and movable action panel, rename/pin, mark read, confirmed archive, unarchive, two-click permanent delete of archived sessions (disposable fixtures only; irreversible), partial-batch failure feedback and reload persistence. Selection/listing must not acknowledge messages. Opening a row preserves its bound agent; configuring an individual agent has no Sessions tab. Pending controls identify absent V3 contracts. Check both themes and narrow viewport; no V2 API calls.
- Agent remove and archive: `/app?tab=agents`. As the owner, tick a disposable fixture agent, Remove it with the two-click confirm (it is archived), open Archived (only the owner sees it), Unarchive it, then remove it again and Delete it permanently (owner only; erases the agent, its sessions and data). As a non-owner member, Remove an agent and verify it leaves your list and the agent's member list while the owner keeps it. Verify failures stay selected with their reason and the default agent has no checkbox.

- Follow-up delivery: `/app?session_id=<disposable-v3-session-id>`. While a run is active, Send two messages and verify the composer stays available and each original user bubble shows Sending — next step with Cancel. Both join the run at its next model step: calls not yet started get a not-run result, and a running call is moved to a background task whose result arrives later; verify no duplicate bubbles. Reload the exact route and restart a fixture while delivery is pending: choices and delivery receipts must persist. Leave two messages queued and verify one combined subsequent run. Stop or fail a fixture and verify Queue held and Resume queue; unresolved effects must block unsafe resumption. Check cancellation, stale revisions in two tabs, reconnect snapshot recovery, attachments, both themes, narrow viewport and the embedded panel. Queue status updates must not advance public message read cursors.

- Modules: /app?tab=app&appView=modules. Installation administrator only. Verify
  explicit install, healthy status, disable, retained-data uninstall and reinstall.
  Ordinary chat remains ready with neither, either or both optional packages.
- Automations: /app?tab=automation, only with an available package. Verify explicit
  destination, one-shot/cron creation, revisioned editing, pause/resume, run now,
  history, recycle/restore, partial-batch feedback, both themes and narrow screens.
  Reload exact approval-waiting conversation after a deliberate restart.
  With an automation that has approved tools, its row offers "Remove tool approvals". In a chat,
  ask for an automation that needs a critical tool: the card "Approve this automation" lists each
  tool, its purpose and its fixed values, and, when the guard judged the call, "Save this check for
  training", ticked. Approve it: the automation's runs use that tool without a card.
- Outbound notifications: /app?tab=outbound_notifications, administrator only with
  the package available. Verify paused creation, explicit receiver signing-key
  provisioning, enable/pause, rotation and bounded receipt history. Keep test
  receivers disposable; never deliver live conversation content.

- MCP: `/app?tab=agents&agent=<authorized-fixture-agent>&agentView=abilities`. Expand MCP and verify live plugin availability, search/manual HTTPS connection creation, explicit tool selection, private bearer input, revisioned enable/disable/remove and reload persistence. Disable mcp_add_connection independently and confirm permitted existing calls remain usable. Read-only capability previews must not mutate connections. Remove or atomically replace the administrator-installed abilities/Core/mcp/package directory and verify immediate tool withdrawal and supervisor lifecycle without restarting the app. Interrupted external calls require reconciliation; no automatic write replay. Test only disposable development connections and restore fixture grants.

- Controlled Builds: /app?tab=builds. Verify unfinished ownership remains visible after receipt filtering/dismissal; resource cards show measured RAM/swap/CPU and eligible compiler controls. Check stale revision feedback, explicit intervention, reload persistence, administrator/CSRF restrictions and takeover preview/reason. An owner must record acceptance and explicitly complete before a waiter acquires fresh published source.

Index: docs/index.md — generated at release from this file's front matter; set status or summary at the top instead.
