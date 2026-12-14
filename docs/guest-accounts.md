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

A new guest id is a plain UUID like any account's (`create_guest`). Test personas are the exception:
`create_test_guest_account` produces `guest_…` ids and sets `is_test_account`.

`GET /access-mode` reports the mode: `access_mode` (`public_registered` | `admin_approval`),
`guest_access` and, in open mode, `onboarding_agent: "shared_default"` — the only onboarding agent
offered. The share-link switch is unrelated and off by default.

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
role, which is why the account generation rotates and old guest sessions end.

## Signing in instead of signing up

Signing in to an existing account attaches the browser to that account; chats made as a guest stay on
the guest account and do not follow. The sidebar sign-in form therefore warns once, before sending
anything (`web/shell/account-panel.js` `sidebarSignIn`): the first press shows "Your guest chats stay
on this guest account and will not open after you sign in. Press Sign in again to continue." and only
the second press submits. The warning is shown in sign-in mode only and does not look the username up.

## Bounds

- Upgrades never apply to test personas, to guests whose session generation is stale, or in
  restricted mode.
- A visitor refused by the app's own daily guest caps (429) is offered Create account instead
  (`chat/session/session.js`, `v3-guest-cap`), which is the upgrade path above. An agent at its own
  cap (503) only says "This agent is busy, try later".

## Admission

App guests and website widget guests go through one admission (`LoginAttempts::admit_guest` in
`crates/modules/accounts/src/throttling.rs`; the agent's rules come from `guest_target` in
`src/api/embed.rs`). It runs before the account is created, so a refused visitor gets no account,
and it spends nothing of the daily sign-up cap (`new_accounts_per_day` counts registered accounts
only). A returning guest whose cookie still names it creates nothing and is not counted.

1. The existing per-minute limit (`per_address_per_minute.guest`, and the widget's 30 a minute).
2. The agent must take guests: active, an owner tier that reads, and for an app link Member access
   open to signed-out visitors (Visitor access on, and the onboarding agent or Share link); a
   widget needs its own "Allow guest chat" and allowed website. Otherwise 403.
3. The agent's daily cap (`docs/person-limits.md`, "Guest limits"). At it the visitor gets 503
   "This agent is busy, try later", in the app chat and the widget, phone and desktop alike.
4. App protection, all per day: the client address group (`guests_per_address_per_day`), the
   browser id (`guests_per_browser_per_day`) and, for guests of an administrator's agent (the
   onboarding agent included), the app-wide total (`app_guests_per_day`). Guests of another owner's
   agent never count toward the app-wide total, so app protection never holds an agent below its
   own allowance. A refusal is 429 with its own message.

The browser id is random and first-party, never a fingerprint: the app keeps it in the `v3_browser`
cookie (HttpOnly, 400 days, set with a browser's first guest), the widget in its own `localStorage`
(`webagent.widget.browser`, sent as `browser_id`). Without one only the address counts. Counts live
in process memory, like the other request limits, so a restart clears them.

## Retention and creation log (Planned, guest limits plan steps 4–6)

**Planned (not built yet).** The settings exist in `config/access/policy.json` and validate, but
nothing reads them yet; the guest sign-in cookie is still the fixed 30 days. Design:
`work/guest-limits/design.md`; values in `docs/person-limits.md`.

- A guest account exists only after a first message. Guest chats are kept for the owner's
  `guest_retention_days` (Free 30, Plus 365) rolling from last use; a guest with no chat follows
  `default_guest_retention_days` (30), which also sets how long the guest stays signed in.
- The guest creation log keeps detail for `guest_log_days` (90), then daily counts only.

## Tests

Admission: `throttling.rs` tests each cap (agent, address, browser, app-wide) and that a refusal
counts nothing; `src/api/accounts/registration.rs`
`app_guests_follow_their_agents_rules_and_refused_visitors_get_no_account` and `src/api/embed.rs`
`widget_guests_resume_and_have_their_own_daily_caps` check the routes, the shared agent count and
that refused visitors get no account. `web/shell/signed-out-open.browser.test.mjs` shows the busy
message at phone and desktop width.

`crates/modules/accounts/src/tests.rs` covers the seven server cases: a new guest id is plain and the
anonymous tier is the marker, an open-mode sign-up upgrades in place (same id, user role, Free tier,
new generation) and skips the new-account charge, a taken username is refused with 409, a stale or
test guest is not upgraded, and restricted mode still creates a pending account. The browser behaviour
is covered by `web/shell/signed-out-open.browser.test.mjs`.

Index: docs/index.md — update this doc's row there whenever you change it.
