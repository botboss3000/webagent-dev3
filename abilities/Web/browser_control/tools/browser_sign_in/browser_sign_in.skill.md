# browser_sign_in

Sign in on a site in the private server browser from the user's vault. The agent names vault
entries; it never sees their values. Asks for approval by default.

## First call

| action | key arguments | returns |
| --- | --- | --- |
| fill | fields [{selector, vault, totp?}], submit | each step's target |
| save_login | origin | saved sign-in |

## Workflow

1. Ask the user to save each value with `request_credential` if the vault lacks it.
2. `browser_read` the sign-in form to find each field's selector.
3. One `fill` call types every field in order and, with `submit`, clicks the button: one
   approval for the whole sign-in, including a one-time code (`totp: true`). Each step reads
   its own target first; a field that fails stops the fill before submit, and no value is
   ever in the result.
4. `browser_read` to confirm the user is signed in, then `save_login` with the site's https
   origin to keep the sign-in for later visits.

## Rules

- A vault entry is typed only into a sign-in field (user name, email, password or one-time
  code, also one known only by its label) on the entry's own https site. A field for a payment card takes one only when it is named like a sign-in field. For a row of single
  boxes give the first box; most pages move on by themselves, so read the page afterwards. A password the person saved from the browser inside the
  app (`signin_…_password`) goes only into a password field.
- Sign-in steps never run inside a `browser_read`, `browser_input` or saved script.
- `save_login` runs only once the page shows the user signed in; it saves the site's cookies,
  so later visits open signed in while they last. Whether a `fill` is replayed when they
  have expired is not established yet: expect to fill again.
