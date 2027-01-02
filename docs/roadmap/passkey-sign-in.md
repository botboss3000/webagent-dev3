---
status: planned
summary: Signing in with a passkey instead of a password is built but not validated, so its button and Add a passkey are hidden and it is not provided to users until it is validated and ready
---

# Sign in with a passkey (2026-12-24)

**Not validated and not provided to users.** The "Sign in with a passkey" button stays hidden until this
feature is validated and ready (user direction, 2026-12-24).

## What is hidden

`PASSKEY_SIGN_IN_OFFERED` in `web/components/passkey/passkey.js` is `false`. That hides the button in the
sidebar sign-in form (`web/components/account-sign-in/account-sign-in.js`, also shown to guests in Manage account) and on the full-page sign-in screen
(`web/shell/sign-in/`), and stops the username field there from offering passkeys.
It also hides "Add a passkey" in Manage account (`web/pages/account/passkeys.js`): an account without a
passkey does not see passkeys under Password and Authentication at all.

## What is not hidden

- An account that already has a passkey still sees them under Password and Authentication, to rename or remove it.
- A passkey already on an account still works as the second step after the password, and to confirm it is
  you. Hiding that step could lock its owner out.
- The server's passkey routes are unchanged.

## Before it is provided to users

1. Validate adding a passkey and signing in with it on real devices: Android, iPhone, and desktop Chrome,
   Edge, Firefox and Safari.
2. Validate the failures: a cancelled prompt, a removed passkey, too many wrong tries, and a browser
   without passkeys.
3. Validate the question about leaving guest chats when signing in with a passkey.
4. End the username field's waiting passkey request when the "You were signed out" box closes (`close` in
   `web/shell/sign-in/sign-in.js`): that box goes without loading the page again, and a browser allows one request per page.
5. Set `PASSKEY_SIGN_IN_OFFERED` to `true`, turn the skipped passkey button test in
   `web/shell/signed-out-open.browser.test.mjs` back on, update
   `web/pages/account/passkeys.browser.test.mjs`, and update `docs/guest-accounts.md` and this file.
