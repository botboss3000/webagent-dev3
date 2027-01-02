---
status: living
summary: Signing in to an agent's website chat with the account of that website - the pass a client's server makes, how a person is found, what ends the access, keys, limits, refusals, what the browser keeps and the owner's card
covers: crates/modules/client_pass/**, crates/signed-token/**, crates/modules/accounts/src/client_connections.rs, crates/modules/accounts/src/client_people.rs, web/embed/website-pass.js, web/pages/agent/embedding/website-sign-in.js, web/pages/agent/embedding/website-sign-in-code.js
---

# Sign-in from a client's website

People who are signed in on a client's website use the agent's chat there as themselves, without signing in again. It needs
an agent with accounts of its own ([account-databases.md](account-databases.md)); an agent on the app's accounts refuses every pass.
The owner switches it on at Agents → the agent → Embedding Options → Sign-in From Your Website.

## How somebody comes in

1. The website's page names a function that fetches a pass: `data-identify="chatPass"` in the chat's tag, or
   `WebAgentWidget.identify(fn)` after a sign-in without a page load. The function asks the client's own server.
2. The client's server answers from its own sign-in session with a pass: a JWT signed with HS256 and a key from the owner's card.
3. When the person opens the chat, its frame asks the loader for a pass and sends it to `POST /api/v3/embed/{agent}/identify`
   `{origin, pass, guest_token?}`. On a first visit, looking at pages alone asks nothing and makes no account.
   Once the person is known in this browser, or chatted there as a guest, every page load asks for a pass and sends it, also
   while the chat is closed.
4. The server answers like a guest sign-in, but with nothing to resume: a credential for an hour at most, counted from when
   the pass was made.

`identify` checks, in this order: the `Origin` header, the website against the agent's list (the app's own address is
refused), the owner's plan, refused passes from this address, the agent's group of accounts, the connection, the key named by
`kid` among this connection's keys only, the signature, the claims, and passes of this person. The usual rules about who may
use the agent come after that, as for everybody.

## The pass

| Part | Rule |
| --- | --- |
| Header | `alg` is `HS256` and `kid` names the key; `crit` is refused, and links to keys are never followed |
| `sub` | The client's own ID for the person: text of 1 to 128 characters, compared exactly (capitals count) |
| `aud` | The connection ID, as one text |
| `iat`, `exp` | `exp` at most 10 minutes after `iat`; the clocks may differ by a minute |
| `name`, `email` | Optional and only shown. A name of over 80 characters, or with characters that nobody sees or that turn the direction of the text, is not used: the person is then "Website visitor". An email from a pass is never the account's verified address |
| Size | 4 KB at most. Any other claim is ignored, `role` too |

The secret is the 43 characters as shown, not their decoded bytes. A pass can be used again until it ends, as tabs and page
loads need it. The card gives the code for Node, PHP and Python; passes made by it with the real libraries are test data
(`crates/modules/client_pass/src/pass/samples.rs`).

## Who it is

- A person is found only by connection and `sub`, never by name or email. Stored is a keyed digest of the two, in the client's file.
- Somebody new gets a Member's account at once, without a password, in the same transaction as that entry. It cannot sign
  in with a password or have one reset.
- A guest of this browser on this website becomes that person and keeps the chats, if the guest's own token is valid here and
  the person is new. A person who was here before is that person, and the guest stays a guest nobody can go back to.
  Their Visitor level as a guest ends with the pass, and the agent's rules decide as for anybody with an account. A level or a
  block the owner gave them stays.
- Everybody let in gets an entry on the agent's People list (Members & Access), under the name from the pass, where the owner can block
  them. The entry gives no access (origin `app_login`): the agent's rules decide at every request.
- Blocked and suspended people stay out, however often they come back.
- The account is made under the app's gate, where the agent's group is asked again: an agent may leave a group only while nobody is in it.

## What ends the access

Every request, and every open view while it lasts, compares the credential with the connection: on, the same `epoch`, the key
still there. So switching off, removing the key, blocking the person under Members & Access or closing the chat page to them
ends it at the next request, and so does suspending their account (an administrator, by the website's ID for them:
[account-databases.md](account-databases.md), "Suspending somebody in a client's accounts"). These people have an account: taking visitors away from the agent (Registered)
does not end their access. Switching on again brings nothing back. `signOut()` ends the credential of the tab it is called in, and the
same website's other tabs in that browser end theirs when they notice. Somebody removed on
the website itself loses access within the hour, when no new pass comes.

The credential's row in `embed_pass` (`app.db`) decides: without it the sealed record `embed:pass:<digest>` opens nothing. A
person has four at most; one more ends the oldest. A restored backup brings no credentials back.

**After a backup was put back the sign-in is off.** Keys removed since the backup are there again, and whoever has one could come in
as anybody. So each group's file keeps the inode number and time of creation it had (`client_file`). Every opening compares them
before the first use: a restart or a release keeps the file, a copy put back is another one. Then, or without that entry, the
connection goes off, `epoch` and `revision` rise above all earlier ones, and the card asks the owner to look through the keys.
Only switching on ends that. Copying the data to another computer or disk does the same, once. A comparison that fails keeps the
file closed. On Windows only the time of creation is compared. The app can't notice a copy written into the existing file, the
whole disk set back, or the original file moved aside and later moved back: for those `--end-all-sign-ins` switches every connection off ([account-databases.md](account-databases.md), "Copies").

## Keys

Two at most, so they can be changed without a gap: make the new one, install it, see it used, remove the old one. The secret is
in the answer that makes the key and nowhere else; it is stored sealed together with its connection and key ID, and a stored key moved
elsewhere does not open. Agents of one group share the connection: the card names the others. Only the agent's owner and
administrators reach these settings, not Operators: whoever has a key can come in as any of the client's people.

## Limits

`client_pass` in `config/access/policy.json`, on the All Settings pages: `max_lifetime_seconds` (600), `clock_allowance_seconds` (60),
`credential_seconds` (3600), `live_credentials_per_person` (4), `passes_per_person_per_minute` (20), `new_people_per_day` (500, for
each connection). The first three stand at the loosest value allowed. Besides these, one address may send 30 refused passes a
minute to an agent; good ones do not count there, so an office behind one address is let in, also when one person's come too often. Four
of an address are judged at once, the next wait. The owner's plan limits apply as to
everybody. New people do not count towards the app's or the group's sign-ups.

## Refusals

A refused pass always gets the same 403, "This sign-in was not accepted." The reason is only in the owner's list on the card,
with the website, the time and, if it is one of the connection's own, the key. The list holds 200 rows and 30 days, equal refusals
within an hour share a row, and it never holds the pass, the person's ID or an address. Too many is 429.

## In the browser

`web/embed/website-pass.js` holds the rules of the page:

- A pass goes from the website's function through the loader to the chat's frame, beside the loader's commands. It is kept nowhere.
- A new pass is asked for when a tenth of the time is left, and when a request is refused. An error or no answer in 10 seconds
  signs nobody out: it tries again with growing pauses.
- A person who came in with a pass is never silently replaced by a guest. If no pass comes, the chat says so and keeps the text typed.
- Nothing of such a person's chat is kept in the browser: no copy of the conversation and no draft. Only their ID in the app is,
  to notice that the next person is somebody else.
- After `identify()` the chat on screen, and the bubble about it beside the chat button, is hidden until a pass shows that it is the same person. A refused pass ends the chat; if
  none comes, it stays hidden and is tried again. A renewal by time hides nothing.
- `null` from the website, `signOut()` or another person ends the chat: it goes from the screen at once, with everything kept
  for it and for an earlier guest, and the chat loads again.
- `/login` and `/signup` say "Sign in on this website to use your account here."
