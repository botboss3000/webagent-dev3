---
status: living
summary: Signing in, guests, mailed links and mail when an agent has accounts of its own - which group of accounts a request is about, what a cookie or link carries, what moving between groups ends
covers: crates/modules/accounts/src/groups.rs, crates/modules/accounts/host/src/group_accounts.rs, crates/modules/access/app/src/sign_in_group.rs, web/chat/core/sign-in-panel.js
---

# Signing in with more than one group of accounts

The app has its own accounts, and an agent can belong to a client with a separate group of accounts in a file of its own
([account-databases.md](account-databases.md), "How an agent gets its own accounts"). Equal usernames in two groups are two people.

## Which group a request is about

| What the request brings | Group |
| --- | --- |
| `agent` in the body of login, register, guest login, password reset or the passkey options | The agent's (`agent` is its ID or its short name). Without `agent`: the app's own |
| The sign-in cookie, a mailed link, a second-step value | The one it names: `<group>.<secret>` |
| A person already known by ID (administrator pages, devices, streams, browsers) | The person's, through the index |

- The name of a group says only where to look. Everything after it is checked in that group's file, and a name the app
  does not have is looked up among the app's own accounts, where it finds nothing.
- A body with `accounts_id` is refused (400): only an agent leads to a group.
- An agent that does not exist counts as none named, so it reads like an agent with the app's accounts. What can be seen is
  that an agent has accounts of its own. A group that cannot be opened is an error, never "no such person" and never the app's accounts instead.
- Setup, the administrator and the approval setting are always the app's own.

`Asked::read` and `GroupAccounts` are the two places that decide this. The auth middleware leaves the group of the sign-in
in the request (`REQUEST_GROUP`), so signed-in routes look nothing up again.

## Going from one group to another

A browser has one sign-in. A sign-in, sign-up or new guest in another group replaces it, and the old one is ended on the
server after the new one worked. The pages ask first (`web/components/account-sign-in/account-sign-in.js`):

- somebody signed in: "This signs you out of (the app) as (name)."
- a guest with chats: "Leave your guest chats?", also before the first message to such an agent. The server refuses the new
  guest with 409 until the page sends `leave: true`, also when it cannot open the old group's file.

When the group of a sign-in cannot be opened, signing out still works in this browser: the cookie is cleared and its notification
devices end (`sign_out_unopened`). Its record in the group's file stays until it runs out, and nothing accepts it while the file
cannot be opened; once it can, the sign-in would count again for somebody who copied the cookie.

`GET /auth/me?agent=ID` answers `other_accounts: true` when the agent has other accounts than this sign-in. Signing up
turns a guest into an account only within one group. A person of a client's group starts in the chat of the agent they signed
in at (`home_agent` in `/auth/me`).

## Limits

Limits per internet address are shared by all groups. They are looked at before a client's file is opened, so an address over its
limit opens none (a guest who comes back with a cookie of that group is no try); the try itself is counted afterwards, as for the app's own accounts. Wrong passwords are counted per group and name. New accounts in a
client's group have a limit for 24 hours, `client_accounts.new_accounts_per_group_per_day` (200), instead of the app's own. People who come with a
pass of the client's website have a limit of their own ([website-sign-in.md](website-sign-in.md)).

## Mail and clean-up

`account_group_due` in the application database lists the client groups with waiting mail or clean-up. The row is written
before the change that needs it is committed, and a visit that fails leaves it due a few minutes later. Clean-up comes back every day. Each group counts its
own mail, and the outbox applies the limits again over all groups. A reset mail names the agent where the person asked; the
other mails name the app.

## Guests

- On a website, the browser keeps its guest under `guest_scope` from the widget's descriptor: one name for all agents with the
  same accounts, a different one for every other group. The widget of an agent with accounts of its own has guests, and with the sign-in from the
  client's website switched on the people signed in there ([website-sign-in.md](website-sign-in.md)); a sign-in with name and password is for the agent's chat in the app.
- Visitors of outside agents are made in the agent's group.
- An expired guest is deleted in its own group. While that cannot be opened, the guest stays and is visited again in an hour.
- The administrator's list of new guests shows those of client groups without details.
