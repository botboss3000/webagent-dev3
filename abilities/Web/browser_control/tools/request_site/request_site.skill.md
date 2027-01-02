# request_site

Ask the user to allow a site for the server browser or the one inside the app after `browser_read` refused it
because it is not on this agent's allowed sites. You never edit the list yourself.

Send `site` (a host such as `example.com`; it covers its subdomains) and a one-sentence
`reason`. The result's `state` says what happened:

| state | meaning | next step |
| --- | --- | --- |
| allowed | already open to the agent: on its allowed sites, approved for this conversation, or any site is allowed (Unrestricted) | open it with `browser_read` |
| requested | the Allow site panel is open for the user | end your turn; you are told their answer and continue by yourself |
| owner_needed | the user cannot edit this agent | tell them the owner must add the site |
| blocked | on the agent's blocked sites | tell the user; only the owner can change it |

The panel offers Allow for this agent (saved to the agent's list for every user), Allow for
me (this conversation, or all my conversations with this agent, for 1, 8 or 24 hours; it then
expires) and Dismiss. Allow for me opens the site in the server browser and the one inside the app, never in the
person's own browser; say so when the agent uses the own browser (Browser setting Own, Both or My browser, then server). In a chat with a visitor, This conversation also opens the site for the visitor, in this chat only; the visitor does not see the panel. Every request is recorded in the action log. Never ask again for a site
the user dismissed; after a grant expires, ask again only when the user's request needs it.
