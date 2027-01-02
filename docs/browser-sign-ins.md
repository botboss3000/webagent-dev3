---
status: living
summary: Saving a sign-in the person made in the browser inside the app, so that the agent can go on there in the server browser - when the card appears, what is kept after Save and where, how the session is renewed, what ends it, and why the agent, the chat and the website never see it
covers: web/pages/shared/saved-sites.js, web/pages/account/saved-sites.js, web/pages/agent/browser/signin.js, web/pages/agent/browser/signin-watch.js, web/pages/agent/browser/sign-in-card.js, crates/modules/browser/host/sign_ins.rs, crates/modules/browser/src/sign_ins.rs
---

# Saving a sign-in from the browser inside the app

The browser inside the app ([browser-page.md](browser-page.md)) keeps its cookies on the person's device. When the person closes the app and the agent
goes on in the server browser ([browser-page-away.md](browser-page-away.md)), that browser is signed in nowhere. So the app offers to save a sign-in. Nothing is saved without the person's **Save**.

## The card

It stands over the website, and in the chat under the browser's card when the tab belongs to that chat. It is no message, and the agent does not
wait for it. It says what is saved, where it is used and how to remove it.

| It appears | When |
| --- | --- |
| After the person signs in | They typed a password, and then the page asked for no password or code for 1.5 seconds, offers no "sign in" without a "sign out", loaded without an error and has cookies. A wrong password or a code step in between brings none, as far as the page shows it: digit boxes beside a "sign out", or a text field named only "PIN" (often a postal code), don't count as a code step, and then the card comes early with the password itself. None comes while the password may still show in plain letters (`mayShow` in `signin.js`): in its own field, in one named like a password, or at the same address with as many filled fields as before and no clear way to sign out that wasn't there before. A card that came too early goes when they type on there or the password shows again |
| When the agent first reads a website that is signed in already | The page shows a "sign out" control in one of the known languages. Without a password only the session can be saved, and the card says so |

All of this must hold, and the server decides it (`keeper` in `host/sign_ins.rs`): the person has an account and is no visitor; the agent's Browser setting is
**Browser page, then server**; they may use the server browser with this agent; the website is https, allowed for the agent here and now, and not the app. In the chat on a website there is no card.

**Not now** keeps nothing and ends the offers for that website in this browser until **Clear browsing data**. **Save** can be pressed 0.6 seconds after the card appears, since the
website decides when that is. A session without a password never takes away a saved password: the saved steps and entries stay, and only the session is replaced. A missed card is better than a wrong one: where the page is unclear, none appears.

## What the person typed

- It is read in the worker only (`LOOK` in `signin.js`), after the person's own keys, in the main page of their tab, and only when one single password field shows that is not for a new
  password, a code, a PIN or a card. The user name is the field before it, or that of the page before. When another name was typed after the password, in another field on a later page, a password after it is not offered until a name stands beside it or is typed in the first name field: whose it is stays open. The held password is wiped when something is typed on a page without a password field, as it may be shown in plain letters there ("show password"). It stays in two cases only. First, the page has a known code field, digit boxes or a clear way to sign out ("sign out" and no "sign in"), and no code field or digit boxes stood beside the password. Second, another user name stands in another field on a later page: then the card still comes, with the name and password from before. Neither holds while the password's own field, or a text field named like a password, shows on the page: then it is always wiped. A "sign out" that stood beside the password already counts for nothing. A name field in the place of the password field, or a different name in the first name field or on the same page, always wipes it. So a search on a page without a clear "sign out", or a code field that is not recognised, ends the offer too. Where the field of a password shown that way is named like one for a user name and by no known word for a password, or serves for both, it can be taken for the name. A code is known only by certain words in the field's name, label or other hints, such as one-time, OTP, PIN or verification code, also inside a name like `otp_code` or `userPin` (`CODE` in `signin.js`). The value is never held either when the field takes only digits or 1 to 8 digits stand in it, so a password of 8 digits or fewer is not offered. After a password, another single field counts as one for a code unless another user name stands beside it; then neither is held. What is left: a code with letters in a field that says nothing, without a password before it, in the very field the password was in, beside a user name written differently than before, or after the card had already appeared, is held like a password.
- It stays in the worker's memory and is dropped with the tab, its sleep, another website, **Not now**, 5 minutes, or a website that is no longer allowed. The page around the browser, the card, the chat, the log and the agent only
  get the website's name and a number.
- After **Save** the worker sends it straight to `POST /api/v3/browser/page/sign-in`. The card's number counts once, for the tab, website and values it was made for.
- The request names the person the browser was started for. When somebody else has signed in to the app in another window meanwhile, the server refuses it. It also refuses a Save when the saved sign-in is no longer the one the card spoke of.
- The website's address is the browser's, never what the page says of itself. A website can therefore only get a card for its own name.

## What is kept

One save is one step in the person's own store: all of it or nothing.

| Record | Holds |
| --- | --- |
| `administrator_browser:site:<id>`, the same as `save_login` makes | Cookies this website gets, the sign-in steps and the names of the vault entries. The server writes the steps from the field names; a page cannot send steps |
| `core_vault:signin_<host>_<random>_user` and `…_password` | The user name and the password, encrypted like every vault entry, for this website's origin only |

- No other store exists. The entries carry `purpose: sign_in`. An entry the person or another tool made is never replaced. A full vault saves nothing and says so.
- A password saved this way is typed only into a password field (`password_only`), by the agent's `browser_sign_in` and by the saved steps alike; anywhere else the server browser refuses. The Git tools, Cloudflare and plugins refuse an entry with this `purpose`, and no credential form or token page can replace it.
- On an agent of another owner the sign-in is kept apart, beside the person's own, and opens for that owner's agents only (PERSONAL-REACH). The person's own agents don't open it, but can type its vault entries on that website, as they can all of the person's.

## Who saved it

The record says in which browser it was saved (`saved_by`): the browser inside the app, a linked browser with the name it had then, or the server browser when an agent
saved it with `save_login`. **Signed-in sites** shows that with the time. A sign-in saved before 2027-01-02 has no `saved_by`, and the page then names no browser. Keeping a session up to date changes neither.
When only a session is saved and an earlier login stays, the record keeps that login's browser too (`login_by`), and the page names both. A sign-in an agent saves with entries of such a login says only "the server browser".

Every save, also one that replaces an older sign-in, adds an entry of the type Account security to the person's notifications ([agent-notifications.md](agent-notifications.md)):
the website, the browser and how to undo it, never the user name or the password. Each website and browser has one entry: the next save there replaces it as a new, unread one, which says so when the earlier one was not read yet. So repeated saves push nothing else out. It is written in the same step as the sign-in (`write` in `host/sign_ins.rs`), so there is none without the other. Somebody who got hold
of a linked browser's secret could save a login of their own, but not unseen. The browser's name is the one given when it was linked; it stands in quotes, without characters that could change the words around it.

## From the person's own browser

The extension shows the card from version 0.22.0 on (`docs/browser-extension-takeover.md`, "Saving a sign-in"). It needs the agent's Browser setting **My browser, then server** (`own_server`, [browser-page-away.md](browser-page-away.md)); with any other, no login is offered or taken.
`POST /api/v3/browser/sign-in` (`extension_sign_in` in `host/sign_ins.rs`) takes a login from a linked browser, with the device's secret:

- Only the user name and the password, never cookies: the session of somebody's everyday browser stays there. The record has no cookies, so the server browser signs in with the saved steps on its
  first visit, whatever the page shows, and keeps the session it gets itself. If that fails, the login is not typed again in that browser.
- The request names an action that browser was given in the last 20 minutes. It tells the chat and so the agent: another browser's action, an old one or one nobody took counts for nothing.
- The same conditions as above hold, with the setting `own_server`. The chat is looked up for the person, who may be in it as its owner or as somebody it is shared with. On another owner's agent the person must have agreed to the website too, and it must have been in the agent's list when the action was ordered.
- It answers with what may be offered and the name of the saved version, never with anything saved.

## Kept up to date

While the person goes on using the website in the app, newer cookies replace the saved ones: compared every 10 seconds, and when the app is hidden. A change is sent only after it has stood for 1.5
seconds, with every awake page of the website having a "sign out" and no "sign in", hidden ones in the page included; a session that changes faster than that is not sent. A page with neither or both may be one after a sign-out: then the saved session stays as it is. It ends when

- a page of the website asks for a password, or shows "sign in" without "sign out", or a protected cookie of the save is gone or empty;
- the person types a password on that website's page again, as it may be another account: only the card's **Update** starts it again;
- the website is no longer allowed, or the browsing data is cleared;
- the sign-in was removed or saved again elsewhere: a renewal names the save it belongs to (`version`) and never makes a new record.

The server browser renews the cookies as before when it signs in again. It too writes only into the record it read.

## Removing it

**Signed-in Sites** in Manage account lists it with the browser it was saved in, for everybody. Browser Control on an agent's Abilities page lists the same ones for those who manage the agent. **Remove sign-in** deletes the record with the two vault entries the card made; entries saved in another way stay. It does not sign the
person out at the website, and a renewal that arrives later changes nothing. Clearing the browsing data in the app removes nothing from the account.

## Limits

- A sign-out is not recognised while an old page still has "sign out" and no "sign in", nor is a change of account without a password typed on that website's page: on another address, in a frame, or with a link or code by e-mail. Then the newer session is saved.
- A website whose "sign out" is in none of the known languages, or is added only when its menu opens, or whose pages always have "sign in" too, is not kept up to date: the session of the last **Save** or **Update** stays.
- The person's own agents can use the entries of a sign-in saved on another owner's agent in a sign-in of their own (`save_login`). Removing the first one takes the entries with it, and the second has to be set up again.
- A website may refuse the same session from another address or ask for a code: the agent then says that it needs the person.
- Pages that sign in through another website's address, or in a frame, are not offered with a password; the session is.
- A website that is allowed for the agent and runs hostile code can read what is typed on it, as in any browser.

## Tests

`src/runtime_tests/browser_sign_ins_tests.rs` (who may, what is kept, removal, renewal, another owner, what the person is told), `a_password_from_the_apps_browser_goes_only_into_a_password_field`
(`crates/modules/worker/src/browser/tests.rs`), `signin.test.mjs`, `signin-watch.test.mjs` and `sign-in.browser.test.mjs` in `web/pages/agent/browser/`.
