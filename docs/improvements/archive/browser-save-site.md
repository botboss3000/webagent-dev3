---
status: done
summary: Archived, built. Browser site saving with save_site and per-user request_site.
---

# Browser site saving: `save_site` and per-user `request_site`

Proposed 2026-12-07 in session "Mobile Swipe Navigation and URLs" by the user (an
administrator). Status: **built** (task `browser-closeout`, user decisions 2026-12-11, superseding the deferral
the same morning):

- `save_site` (Browser Control): default policy Operator `require_approval`, Member and Visitor
  `off`; `critical`, so it is in the action ledger. Once allowed it adds the host to the agent's
  allowed sites exactly as the Abilities page does (`add_browser_site` in
  `src/api/ability_admin.rs`, same validation and revision fence), for every user of the
  agent. Who may call it is the tool policy's: an owner who widens it to members or visitors
  lets them save sites without an editor check.
- `request_site`: now `critical`. Its Allow site panel offers Allow for me (this chat, or all
  my chats with this agent; 1, 8 or 24 hours, capped at 24) and Allow for this agent. Grants
  expire: per chat under `administrator_browser:site_once:{sid}`, across chats under
  `administrator_browser:site_grants:{agent}` in the answering user's store.
- The panel's answer completes the request (user direction 2026-12-11): `decide_site` sends
  the outcome into the conversation as the answering user's message (as an answered question
  panel does), for example "Allowed example.com in this chat for 1 hour.", which starts the
  agent's next turn; the panel closes instead of asking the user to tell the agent to
  continue. A dismissal is sent the same way. The first version staged a background notice
  instead; delivering it held the account's loop dispatcher for about three minutes
  (see `docs/improvements/notice-delivery-stall.md`), so it was replaced.
- Fixed on the way: the add-site helper refused the first site of an empty list (it assumed
  an empty list allowed any public site, true before the strict list).
- The open questions below are answered by these decisions, except app pages, which a saved
  site still cannot reach (the `browser-pages.json` rules apply).

**Decided 2026-12-11:** `save_site` is on by default for agent operators (owners and editors
of the agent) and off for members and visitors. Agents already learn their sites with
`browser_read` `allowed_sites` (task `browser-sites-chat`).

## Problem

The agent's private browser cannot reach sites or app pages it needs to verify work (for
example the agent Abilities page after the Task Progress settings release). `request_site`
asks for one site in a chat panel, but nothing persists or is tracked in the action ledger,
and chat panels never authorize actions.

## Agreed design (user decisions)

1. **Two tools.**
   - `save_site`: saves a site for the agent, so it affects every user of that agent.
     Default access **agent operators** (owners and editors; decided 2026-12-11, was Owner
     only); an owner may change it to members or other
     capability tiers (their prerogative). Marked **critical** so it is recorded in the
     action ledger.
   - `request_site`: per user, one-time by default.
2. **Protected form for both.** Each shows the same server-protected form as the
   credential request (`request_credential`): the user's click is bound by the server to
   that exact tool call, so a model-written chat message cannot imitate it. Because the
   user must click regardless, no extra approval gate is needed, even in Auto mode.
3. **Remember per user.** `request_site`'s form offers a "remember" option like saved tool
   approvals, so one user can auto-approve the same site later: effectively `save_site`
   scoped to that user.

## Open questions

1. **App routes:** may a saved site include the app's own pages (e.g. an agent's
   Abilities page)? This is the only way it helps verify app UI. Proposed: owner-only,
   exact routes, and pages that change settings, Administrator, Builds and Host Admin stay
   closed (current signed-in browser rule).
2. **Removal:** an unsave path for agent-saved sites and per-user remembered sites, also
   ledgered; where users see and revoke them.
3. **Tier ceiling:** changing `save_site` access to other tiers must not raise a tier's
   permission ceiling by settings alone.
4. **Tool overlap:** confirm two tools stay distinct in guidance (agent-wide persistent vs
   per-user) so agents pick the right one.
5. **Ledger for request_site:** should a remembered per-user approval also be ledgered?

## Prerequisites and related open items

- **Navigate bug:** item 4 in [browser-control-friction](browser-control-friction.md):
  done (task `browser-strict-sites`).
- **Interim check:** `test_login` as a non-admin tier can verify the Abilities page shows
  Doc Closeout and hides the three admin-only Task Progress rows; not yet run.
- **User check pending:** the user has not yet confirmed the Task Progress settings appear
  on the agent Abilities page (released in job `684401fc`).
- **Alternative proof:** a `ui_test` rendering the Abilities page with these settings.

## Suggested order

Fix navigate (item 4), then build `save_site` with owner-only app routes and the
per-user `request_site` remember option, then use it to verify the admin view.

## Release lane

Tool code, protected form and ledger: broker build. Skills and `tool.json`: live files.

## Acceptance

- `save_site` by a non-owner is refused by default; an owner's call shows the protected
  form and, after the click, persists and appears in the action ledger.
- `request_site` with "remember" auto-approves the same site for that user only.
- A model-written message cannot complete either form.

Back to the [improvements list](../README.md).

## Completion

Completed 2026-12-11: save_site and request_site remember options in 8aabd1a; the Allow site answer sent as the user's message in 0554387 (after 7dd338a's notice was replaced); verified live.
