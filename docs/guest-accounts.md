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
`create_guest_account`). The app does not show a full-page sign-in in this mode; restricted mode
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
- A guest that reached the daily guest cap is offered Create account instead of more messages
  (`chat/session/session.js`, `v3-guest-cap`), which is the upgrade path above.

## Limits and retention (Planned, guest limits plan step 2+)

**Planned (not enforced yet; guest limits plan step 2+).** The settings exist in
`config/access/policy.json` (`request_limits` and the Free and Plus `owner_limits`) and parse and
validate today, but guest creation does not read them yet; the 50 a day `new_accounts_per_day`
cap still counts guests and the sign-in cookie is still the fixed 30 days. The values and what
they will do are in `docs/person-limits.md` ("Guest limits and retention"); the agreed design is
`work/guest-limits/design.md`. In short, once built:

- Each agent admits `new_guests_per_agent_per_day` new guests a day (Free 10, Plus 200) for the
  app and widgets alike; the app also caps guests per address (20), per browser id (5) and
  in total (500) a day, and a refused visitor sees "This agent is busy, try later" with no
  account created.
- A guest account exists only after a first message. Guest chats are kept for the owner's
  `guest_retention_days` (Free 30, Plus 365) rolling from last use; a guest with no chat follows
  `default_guest_retention_days` (30), which also sets how long the guest stays signed in.
- The guest creation log keeps detail for `guest_log_days` (90), then daily counts only.

## Tests

`crates/modules/accounts/src/tests.rs` covers the seven server cases: a new guest id is plain and the
anonymous tier is the marker, an open-mode sign-up upgrades in place (same id, user role, Free tier,
new generation) and skips the new-account charge, a taken username is refused with 409, a stale or
test guest is not upgraded, and restricted mode still creates a pending account. The browser behaviour
is covered by `web/shell/signed-out-open.browser.test.mjs`.

Index: docs/index.md — update this doc's row there whenever you change it.
