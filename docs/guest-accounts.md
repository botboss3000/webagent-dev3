---
status: spec
covers: crates/modules/accounts/src/guest_*.rs, crates/modules/accounts/src/widget_trial.rs, crates/modules/access/app/src/guest_archive.rs, crates/modules/access/app/src/guest_rules.rs, crates/modules/storage/host/src/guest_archives.rs, web/pages/agent/members/archive.js, web/chat/core/guest-notice.js, web/chat/core/sign-in-panel.js, web/components/account-sign-in/*
summary: Guest accounts: the anonymous-tier marker, open-mode guests, the in-place sign-up upgrade (quota skip, session rotation, kept chats), `/login` and `/signup` in the chat, one guest per website (app cookie, widget site token), the sign-in warning, guest admission (per-agent caps, app protection, busy message), retention (the minute retention pass, rolling sign-in, dry run, audit, ended sign-in sweep), the guest archive (expired chats kept for the agent owner, the guest notice, owner-only card, archive space, yearly clean-up) and the creation log (persistent daily caps, refusals, pruning to daily counts, Users page view)
---

# Guest accounts

A guest is an ordinary account row with the anonymous tier: the role `guest` is derived from the
tier (`Role::for_tier`), not stored as a separate flag. Guests have no password, are always active
and approved, and own their chats and sessions like any other account. Everything below is about
the app's guests; website widget guests have their own caps and Origin rules
(`docs/chat-widget.md`), and who pays for a guest's use is in `docs/person-limits.md`
("Who pays for a guest").

## Where guests come from

In open registration mode (`public_registered`) the app boots signed out and the chat shell creates
the guest on the first message (`chat/session/session.js`, `crates/modules/accounts/src/repository.rs`
`create_guest_account`). The sign-in (`POST /auth/guest-login`) names the agent the visitor is about to
chat with (`{"agent": …}`, default `shared_default`), and the guest is admitted under that agent's
rules before anything is created ("Admission" below). The app does not show a full-page sign-in in this mode; restricted mode
(`admin_approval`) keeps the sign-in page and creates no guest.

**Guests from a chat link.** Somebody signed out who opens a link to a shared chat
([shared-conversations.md](shared-conversations.md)) can continue as a guest with a name: `POST /auth/guest-login` with
`{"invitation": token, "name": …}`. The link stands in for the Share link only: open mode, an active
agent that takes visitors (Visitors chosen under Members & Access), the owner's plan and every cap below still apply (`invited_guest_target` in
`crates/modules/access/app/src/guest_rules.rs`). The name is 1 to 40 characters on one line; a browser that already has a
guest keeps it, and its name changes only while it is still "Guest". Everywhere in the chat the name is followed by "(guest)". The link's place is
used only when the guest then joins.

A link made in a website's chat works the same way: it opens the app's join page, so the website's allowed addresses play no part in joining. Where the agent's
owner set a return page, the guest may go on at the website as the same guest: Connect there gives them the agent's visitor
membership ([shared-conversations.md](shared-conversations.md), "Back to the website"). Where the owner's
plan has no public visitors, somebody without an account is asked to sign in there.

A new guest id is a plain UUID like any account's (`create_guest`). Test personas are the exception:
`create_test_guest_account` produces `guest_…` ids and sets `is_test_account`.

`GET /access-mode` reports the mode: `access_mode` (`public_registered` | `admin_approval`),
`guest_access` and, in open mode, `onboarding_agent: "shared_default"` — the only onboarding agent
offered. The share-link switch is unrelated and off by default.

## One guest per website

A visitor has one guest per website, shared by the agents on that website; unrelated websites never
share a guest.

A website can also let in people who are signed in on it ([website-sign-in.md](website-sign-in.md)): somebody new keeps the
chats of their guest here, and the browser forgets the guest's tokens.

- **The app is one website.** The app guest is the `v3_session` cookie on the app's own site, so
  every agent the visitor chats with in the app (the onboarding agent, another agent's app link)
  uses that one guest. `POST /auth/guest-login` from a browser whose cookie still names a guest
  returns that guest whichever agent it names, creates nothing and is not counted ("Admission").
- **A website with widgets.** A widget guest returns through its resume token
  (`docs/chat-widget.md`, "Returning visitors"), which works only on its own website (the exact
  origin). The widget keeps a guest's token for its agent and also for the website
  (`webagent.widget.guest:<guest_scope>`, [accounts-sign-in.md](accounts-sign-in.md)), so another
  agent's widget on that website reconnects the same guest: `POST /api/v3/embed/{agent}/resume`
  takes a plain guest's token from another agent on the same origin when this agent takes
  visitors (`docs/person-limits.md`, "Who can use an agent"; open mode), and gives the guest this agent's visitor membership if it
  has no membership row (a row the visitor left or was removed from stays as it is;
  `join_site_guest` in `src/api/embed.rs`). It creates no account, so no new-guest cap counts it,
  as with an app guest opening another agent. A signed-in visitor's widget connection stays with
  the agent they connected, since each agent needs its own Connect.
- **Unrelated websites.** No cookie reaches a widget (it sends none), and a resume token is refused
  on any other origin, so each website's first message makes its own guest. A widget placed on the
  app's own site is therefore its own widget guest, not the app cookie's guest (**Open**).
- **Agents of different owners** on one website share the guest by default (**Open**: revisit if
  owners need their visitors kept apart).
- Signing up upgrades the app guest in place (below), so the account keeps the guest's id and its
  chats with every agent.

## Sign-up upgrades the guest in place

A visitor who chatted as a guest keeps those chats when they sign up. `POST /auth/register` decides
before creating anything (`crates/modules/accounts/src/registration_api.rs`: `guest_for_upgrade`,
`register`):

- The upgrade happens only in open mode, and only when the request's own cookie names a guest that is
  active, approved, not a test account, and whose stored generation still matches the session
  document. Otherwise sign-up creates a new account as before; restricted mode always does.
- Input checks and the registration rate admission (`Admission::Registration`) apply to both paths.
- The upgrade spends no `new_accounts` charge: it creates no account, so the daily sign-up cap
  (50 by default) is untouched. Every other sign-up spends one, exactly as before.
- The chosen username must not belong to another account, or the call fails with 409.

`Repository::upgrade_guest` (in `crates/modules/accounts/src/repository.rs`) then does the conversion
in one `BEGIN IMMEDIATE` transaction. It re-checks the guest in the row it is about to change (role
`guest`, not test, `active`, approved, generation equal to the one the browser presented), then
writes the username, password hash and display name, sets the role and tier from the installation's
initial access (user role, Free tier), bumps `access_revision`, and audits `account_upgraded`. It
issues a new generation, so every earlier sign-in of that guest — other tabs, other devices — stops
working. The account id and all stored chats stay the same.

Sign-up then logs out the old guest token and issues a real session through the normal login path, so
the visitor is signed in when the call returns; no second sign-in is needed. Agent memberships are
not copied by the upgrade: access records re-evaluate against the agent's own policy and the new
role, which is why the account generation rotates and old guest sessions end. In chats of other people the
person joined as a guest, the "(guest)" mark stays until they join that chat again.
What the browser inside the app kept for the guest on this device is deleted ([browser-visitors.md](browser-visitors.md)).

## Signing in instead of signing up

Signing in to an existing account attaches the browser to that account; chats made as a guest stay on
the guest account and do not follow. When this browser's guest has any chat, open or archived, the
sidebar sign-in form therefore asks in a dialog before sending the sign-in (`web/components/account-sign-in/account-sign-in.js`,
which Manage account shows a guest too; the shared `confirmDialog`): "Leave your guest chats?", with Cancel and Sign in.
Cancel or Escape sends nothing and keeps what was typed; Sign in continues, and the dialog is not
shown again on that page. "Sign in with a passkey" would ask the same way, but it is
hidden until it is validated (`docs/roadmap/passkey-sign-in.md`). With no guest account or no
chats there is no dialog and the first press signs in; if the chat list cannot be read, it asks.
Create account never asks, and nothing looks the username up. It takes a username and the password typed
twice, says at once while typing when they differ, and sends nothing until both match; the display name starts as the username and can be changed in
Manage account.

## In the chat

Typing `/login` or `/signup` in a chat opens the same form on a card in the panel above the message
box, where approvals show (`web/chat/core/sign-in-panel.js`). Either command opens a card with both
forms, `/login` on Sign in and `/signup` on Create account; it also has "Forgot password?". The
command is never sent: nothing typed after it reaches the agent, a model or the stored draft, and it
creates no guest account and no chat. Case does not matter, and one card replaces another.

- **Signed-out visitor or guest:** the form, with the same guest-chats question as in the sidebar.
  Creating an account keeps the open chat; a guest who signs in comes back on the same agent
  without the guest's chat.
- **Already signed in:** the card says who is signed in and offers Sign out, which ends the sign-in
  for the whole app in this browser. In the browser extension's side panel it opens the app to sign out there instead.
- **Website widget:** the card holds no password field; its button opens sign-in in a popup at the
  app's address (`docs/chat-widget.md`, "Authentication and limitations").

The chat opens the card itself where an account is needed (Bounds below). The card uses the accounts
of the chat's agent, the sidebar the app's ([accounts-sign-in.md](accounts-sign-in.md)).

## Bounds

- Upgrades never apply to test personas, to guests whose session generation is stale, or in
  restricted mode.
- A visitor refused by the app's own daily guest caps (429) is offered Create account instead,
  on the card in the chat (`chat/session/session.js`), which is the upgrade path above; the message
  stays in the message box. An agent at its own
  cap (503) only says "This agent is busy, try later".

## Admission

App guests and website widget guests go through one admission (`Repository::admit_guest` in
`crates/modules/accounts/src/guest_log.rs`; the agent's rules come from `guest_target` in
`src/api/embed.rs`). It runs before the account is created, so a refused visitor gets no account,
and it spends nothing of the daily sign-up cap (`new_accounts_per_day` counts registered accounts
only). A returning guest whose cookie still names it creates nothing and is not counted.

1. The existing per-minute limit (`per_address_per_minute.guest`, with `.invitation` besides for a guest from a chat link, and the widget's 30 a minute).
2. The agent must take guests: active, an owner tier that reads, and Visitors chosen under
   Members & Access; an app link also needs an owner plan with `public_visitors`, and Share a WebAgent
   link or a working link to one of its shared chats (the onboarding agent needs neither), a widget its allowed website. Otherwise 403.
3. The agent's daily cap (`docs/person-limits.md`, "Guest limits"). At it the visitor gets 503
   "This agent is busy, try later", in the app chat and the widget, phone and desktop alike.
4. App protection, all per day: the client address group (`guests_per_address_per_day`), the
   browser id (`guests_per_browser_per_day`) and, for guests of an administrator's agent (the
   onboarding agent included), the app-wide total (`app_guests_per_day`). Guests of another owner's
   agent never count toward the app-wide total, so app protection never holds an agent below its
   own allowance. A refusal is 429 with its own message.

The browser id is random and first-party, never a fingerprint: the app keeps it in the `v3_browser`
cookie (HttpOnly, 400 days, set with a browser's first guest), the widget in its own `localStorage`
(`webagent.widget.browser`, sent as `browser_id`). Without one only the address counts. The daily
caps (steps 3 and 4) count the guest creation log below over the last 24 hours, checked and
recorded in one write transaction, so restarts and deploys keep them; the per-minute limit (step 1)
stays in process memory like the other request limits.

**Visitors of outside agents** ("Continue as visitor" on `/oauth/authorize`, `docs/outside-agents/access.md`
section 7) are guests too, one for each connection, marked `outside_visitor` in the account record. They
follow rule 2 as an app link and have one cap: the lowest of
`outside_agents.visitors_per_agent_per_day`, the owner's tier ceiling and the agent's own New guests per
day (`Repository::admit_outside_guest`). Steps 1, 3 and 4 neither count nor limit them, and at the cap they
get the same 503. No browser is ever signed in as such a guest.

## Creation log

Every new-guest attempt that reaches the daily caps (steps 3 and 4 above) is one entry in the
`guest_creations` table of the application database (`crates/modules/accounts/src/guest_log.rs`):
admitted (`admitted`, or `admitted_outside` for a visitor of an outside agent, which no other cap
counts), or refused with the limit that refused it (`agent_busy`, `address`, `browser`,
`app_wide`). Attempts refused earlier (the per-minute limit, an agent that takes no guests, a
paused widget) are not logged. A refusal repeated within an hour from the same address group and
browser id, for the same agent and limit, raises that entry's `repeats` and `last_at` instead of
adding a row, so a client retrying past its cap adds at most one row an hour.

- **Plain columns** (`docs/build-protocol.md` B4): entry id, time, last time, repeats, agent id,
  whether it counts app-wide, the result, the created guest's id, and keyed lookup values (HMAC
  under the installation's lookup key, `address_lookup.rs`) of the address group, its network and
  the browser id, which the caps and pattern views count without decrypting.
- **Sealed detail** (table `guest_details` in the accounts' own file, [account-databases.md](account-databases.md), written right after its entry; entries made before that table
  existed hold it themselves, and an entry without detail still counts toward every cap): the address group (IPv4 address or IPv6 /64), its network (IPv4 /24, IPv6
  /48), app, widget or outside agent, the widget's website, the browser id, `user-agent`, `sec-ch-ua-platform`,
  `sec-ch-ua-mobile`, `accept-language`, `referer` and `origin` (each cut to a fixed length), and,
  only when the edge proved the client address (`client_source` in `throttling.rs`), Cloudflare's
  `cf-ipcountry`, `cf-ipcity` and `cf-region` and an `x-webagent-asn` header. Cloudflare sends no
  network number (ASN) by default; a Cloudflare request header rule adding `ip.src.asnum` as
  `x-webagent-asn` fills it, and city and region need Cloudflare's visitor location headers.
- **Retention.** Entries older than `request_limits.guest_log_days` (90) are added to
  `guest_creation_days` (attempts per day, agent and result, repeats included) and deleted, at most
  500 a pass (their detail goes by its own time, also 500 a pass), by the minute guest retention pass below; daily counts go after
  `request_limits.guest_log_count_days` (730, not in the shipped policy file).
- **Administrator view**: Administrator → Users → Guest creations
  (`GET /admin/access/guest-creations?days=&limit=&refused=`, administrators only): attempts per
  result over the chosen window (daily counts included once detail is gone), the newest entries
  with their detail, and the networks and browser ids behind more than one entry (attempts,
  admitted, distinct addresses, browser ids or networks, agents, last time, detail of the newest entry that has any).
- Agents → Members & Access → Access & Limits shows the agent's managers its guests in the last 24
  hours from the same log (a count only), with its guest limits and, on the Visitor level, retention (`docs/person-limits.md`).

## Retention

Each guest chat is kept for its agent's retention, counted from the chat's last use (its newest
message or direct call of an outside agent, or its creation when it has neither): the agent owner's tier `owner_limits.guest_retention_days`
(Free 30, Plus 365), or `request_limits.default_guest_retention_days` (30) for an administrator's
agent (`shared_default` included), an owner whose plan sets none, or an agent that is gone
(`guest_retention_days` in `src/api/embed.rs`; rules in `crates/modules/accounts/src/guest_retention.rs`).
An owner tier that cannot be read is an error and the guest is tried again later, never the
shorter default. A guest with no chat left is deleted once `default_guest_retention_days` have
passed since it was created (`created_at` in its record), so a visitor whose first message was
refused, or who never sent one, goes 30 days after creation. A guest who joined somebody else's chat also stays until that chat's agent's
retention has passed since they joined or since the chat's last activity, whichever is later (`joined_until`); that chat itself
is never deleted by this pass. When the guest goes, their place in it goes too and what they wrote stays. A visitor of an outside agent is not
deleted while one of its connections is open or ended less than 7 days ago; its chats expire as usual.

**Sign-in lasts as long and rolls.** The app guest cookie (`POST /auth/guest-login`) lasts the
retention of the agent the visitor signs in for (the default when that agent takes no guests). Its
sign-in record keeps the length as `rolling`, and the authentication middleware moves its end and
the cookie's `Max-Age` forward by that length after a successful request, at most once a day
(`extend_rolling_session` in `crates/modules/accounts/src/sessions.rs`, `roll_guest_sign_in` in
`src/api/auth.rs`); the write replaces the record only while it still holds the bytes the request
read. Website widget resume tokens follow the same agent retention from their last use
(`docs/chat-widget.md`). Other sign-ins never roll.

**The retention pass.** Every guest has one `account_due` row of kind `guest_expiry`
(`docs/build-protocol.md` B1): written a day after creation (both the app and the widget), and
on the first pass after each API start for any plain guest without one (candidates by plain
columns: username equal to the id, not a test account). The API's minute scheduler
(`tier_end_service` in `src/access_jobs.rs`) runs `pass` in
`src/api/accounts/guest_retention.rs`:

- It skips the pass while the app is not healthy (not serving, or a loop not live, as
  `/health/ready` also requires) and stops between batches when that changes.
- It visits at most 25 due guests per pass. A visit reads the record again, and anything but a
  plain guest (an upgraded account, a test account, a gone account, the administrator) only loses
  its row. It deletes each expired chat the way the Sessions page does: archive, then delete with
  its sub-agents, runs, automations and browser folder (`delete_session` in
  `crates/modules/files/host/api/storage_cleanup.rs`). It then deletes the guest once none is
  left, or moves the row to the earliest remaining expiry, so a chat in use keeps moving its
  guest's visit forward. A failed visit is tried again an hour later.
- Deleting a guest removes its memberships in every agent (through the access repository's
  writer, which raises the agent's revision and keeps an audit receipt) and the legacy
  application-database copy, its `agent_users` rows, its widget resume tokens with their live
  credentials, its outside agents' connections with their tokens, links and pages, then in one transaction its profile, sign-in tokens, second factors, passkeys,
  passkey challenges and account row (`Repository::delete_guest`, which re-checks it is a plain
  guest), then its folder `user_data/<id>` and every `account_due` row. The pass then deletes the
  removed guests' sign-in records in one sweep over them. Usage ledger rows stay: they are the
  owner's counts and follow their own retention.
- Audit (application `events`, encrypted): `guest_chats_expired` (guest id, chat count, session
  ids) and `guest_expired` (guest id, chat count and ids, memberships and widget tokens removed)
  for each deletion; each pass that visited anyone also logs one `Guest expiry pass` line in the
  API log (counts and ids).
- **Clean-up.** Each pass (dry run or not) also prunes one batch of the creation log (above) and,
  every 10 minutes, takes one step of the ended sign-in sweep: up to 500 sign-in records (`auth:`
  and a token digest) in key order, each decrypted to read its end; those that ended go, only while
  unchanged. Nothing else removed ended sign-ins before, so every guest deletion's sweep decrypted
  them all.
- **Dry run.** `request_limits.guest_expiry_dry_run: true` makes the pass report only, at most
  hourly, over up to 2,000 due guests: the same log line plus a `guest_expiry_dry_run` audit event
  with the counts and ids it would delete. It deletes nothing and moves no row; it does record a
  missing `created_at` (guests from before 2026-12-14 start their clock at their first visit).
  Absent or false means delete.

## Guest archive

Before the pass deletes an expired guest chat, it copies it into the guest archive of the chat's
agent's owner (`archive_chat` in `crates/modules/access/app/src/guest_archive.rs`; rules in
`crates/modules/accounts/src/guest_archive.rs`). The owner can read, download and delete it for
`request_limits.guest_archive_days` (365; 0 archives nothing), then it is deleted for good.

- **What is kept.** One archive per expired top-level chat: the agent's id and name, the chat's
  title and creation time, a guest label ("Guest" and the first 6 characters of the guest id) and
  what the guest and the agent said, in order (role, text, time; only the roles `user` and
  `assistant`, an allowlist: notices such as run failures stay out). A guest message's attachments are kept only as name,
  type and size (`kept: false`); the files are not. Nothing else: no runs, tool calls, context,
  approvals, memories, sub-agent chats, folders or account data. An archive holds at most 16 MiB of
  JSON; past it the oldest messages are left out and counted (`omitted`).
- **Who is archived.** Only guests created after archiving began: the first pass of the release that
  tells guests writes `guest_archive_since` in the application database once, and a guest's
  server-side creation time is compared with it, never a chat's time. Older guests were told their
  chats are deleted, so theirs are. Chats a guest deleted, and chats of a guest who signed up, never
  reach the pass.
- **Where and how.** In the owner's own store: the file `user_data/<owner>/guest-archives/<id>.bin`
  (the JSON, zstd-compressed, sealed with the installation key; the associated data
  `guest-archive:v1:<owner>:<id>` binds it to the owner and the id) and one `guest_archives` row in
  `<owner>.db` (agent, guest label, sealed title and times, messages, archived at, delete after,
  bytes). `id` is a SHA-256 of the guest and chat ids, so a retry writes the same archive. Order:
  the owner's clean-up row is set to at most a day ahead, the file is written to a temporary name,
  fsynced, renamed and its folder fsynced, then the row is inserted (`ON CONFLICT DO NOTHING`), then
  the chat is deleted. A retry that finds the row goes straight to the delete; any failure keeps the
  chat for the next visit. An agent or owner that is gone means no archive (the audit says why).
- **Archive space.** Archive bytes count in the owner's storage (`StorageInputs::guest_archives`).
  They have their own cap, `request_limits.guest_archive_percent` (10) of the owner's storage limit:
  under it an archive is written even when the owner is over the limit; past it the chat is deleted
  without a copy, counted in `guest_archive_skipped` and shown on the page. Older archives are never
  dropped to make room.
- **Telling guests.** Where a visitor starts chatting as a guest (the app's signed-out chat and the
  website widget) a line says "Guest chats are kept for N days after their last use. After that, the
  owner of <agent> keeps a copy for 1 year and can read it." (`web/chat/core/guest-notice.js`; the
  numbers come from `guest_notice` in `GET /auth/access-mode` and the widget descriptor). The
  Visitor level on Members & Access names the archive days too.
- **Only the owner.** `GET /guest-archives?agent_id=`, `GET /guest-archives/{id}` (a page of 50
  messages), `GET /guest-archives/{id}/download` (Markdown, `Content-Disposition: attachment`,
  `nosniff`) and `POST /guest-archives/delete` (`ids`) read the caller's own store only, so another
  account, an Operator or an administrator finds nothing (404); guests and restricted credentials
  are refused. The owner sees them in the Guest archive card on Members & Access
  (`/agent/<name>/members`, owner only; `web/pages/agent/members/archive.js`): a table with one row per chat (its guest, messages, size, and when it
  was archived and will be deleted), opening to its messages as plain text (guest text is untrusted, never rendered as HTML),
  Download, Delete and, for a guest with several chats, Delete all of that guest, each asking once more. Audit: `guest_archive_deleted`.
- **Clean-up.** Each owner with archives has one `account_due` row of kind `guest_archive_expiry` at
  its earliest delete-after. After each (not dry-run) guest pass, `clean_up` visits at most 25 due
  owners: it deletes expired archives (file, then row), removes files older than a day that have no
  row (a crash between file and row), audits `guest_archives_expired` and moves the row on or removes
  it. Deleting an agent also deletes its guests' archives; a deleted owner account takes them with
  its folder. Nothing moves an agent to another owner today; whatever adds that must delete the
  agent's archives in the old owner's store, never re-seal them for someone else.

## Tests

Retention: `crates/modules/accounts/src/guest_retention.rs` tests expiry by tier, rolling use, the
account going only after its last chat and chatless guests; `crates/modules/accounts/src/tests.rs`
`a_guest_sign_in_rolls_forward_once_a_day_of_it_is_used` and
`only_plain_guests_can_be_deleted_and_upgraded_or_test_accounts_never`;
`crates/modules/accounts/src/guest_archive.rs` tests the archive's id, label, who is archived, the
space, what a message keeps, the size bound and the download; `src/api/accounts/guest_retention.rs`
`expired_guest_chats_are_archived_for_the_agent_owner_only` archives a chat, leaves an older guest's
unarchived, proves the owner-only routes, the download headers and the yearly clean-up;
`web/pages/agent/members/members-page.browser.test.mjs` the Guest archive card at phone and desktop width.
`src/api/accounts/guest_retention.rs` runs the pass end to end (dry run, a chat expiring while a
newer one keeps the guest, the guest and its sign-in going with its last chat, upgraded and test
accounts untouched, the backfill, the health skip and a Plus owner's 365 days).

One guest per website: `src/api/embed.rs` `one_guest_per_website_is_shared_by_its_agents` (another
agent on the same website reconnects the same guest and creates nothing, another website gets a new
guest, an agent without guest chat and a signed-in token are refused) and
`src/access_moved_tests/registration.rs`
`an_app_guest_is_one_guest_for_every_agent_and_sign_up_keeps_its_id`.

Admission and the creation log: `crates/modules/accounts/src/tests/guest_log_flows.rs` tests each
cap (agent, address, browser, app-wide), that a refusal counts nothing and the counts survive a new
repository (a restart), repeated refusals sharing one entry, no address or browser id in plain
columns, the administrator view and its pattern groups, pruning to daily counts in batches, and the
ended sign-in sweep and the separate cap of outside agents' visitors; `guest_log.rs` tests that location headers are kept only from the edge; `src/access_moved_tests/registration.rs`
`app_guests_follow_their_agents_rules_and_refused_visitors_get_no_account` and `src/api/embed.rs`
`widget_guests_resume_and_have_their_own_daily_caps` check the routes, the shared agent count and
that refused visitors get no account. `web/shell/signed-out-open.browser.test.mjs` shows the busy
message at phone and desktop width.

`crates/modules/accounts/src/tests.rs` covers the seven server cases: a new guest id is plain and the
anonymous tier is the marker, an open-mode sign-up upgrades in place (same id, user role, Free tier,
new generation) and skips the new-account charge, a taken username is refused with 409, a stale or
test guest is not upgraded, and restricted mode still creates a pending account. The browser behaviour
is covered by `web/shell/signed-out-open.browser.test.mjs`.

Index: docs/index.md — generated at release from this file's front matter; set status or summary at the top instead.
