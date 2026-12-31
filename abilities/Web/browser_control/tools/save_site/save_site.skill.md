# save_site

Save a site to this agent's allowed sites, for every user of the agent. It is the same as the
owner adding the site under Browser Control, Allowed sites, so use it only when the site is
needed for this agent's work in general. For one user or a limited time, use `request_site`.

Send `site` (a host such as `example.com`; it covers its subdomains) and a one-sentence
`reason`. By default an operator approves each call, and members and visitors do not have
the tool; the agent's owner may change that. Every call is recorded in the action log.

| state | meaning | next step |
| --- | --- | --- |
| saved | added to the agent's allowed sites | open it with `browser_read` |
| allowed | already on the list, or the agent may open any site (Unrestricted) | open it with `browser_read` |
| blocked | on the agent's blocked sites | tell the user; only the owner can change that |
