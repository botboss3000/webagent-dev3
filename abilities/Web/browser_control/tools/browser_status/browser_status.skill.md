# browser_status

Which browser this chat's browser tools (browser_read, browser_input, browser_sign_in, browser_test,
browser_record) drive.

- `status`: the agent's `browser` setting (`server`, `own`, `both`, `page`, `page_server` or `own_server`), this chat's browser
  (`server`, `own` or `unknown`), who chose it (`person`, `agent`, or `away`: the app or their own browser was closed) and their reason, and whether
  the person's own browser is ready (`own_browser`: `ready`, `not_linked`, `offline`, `outdated`)
  with the next step to tell them. While the chat uses the own browser, `sites` lists its
  `allowed` hosts, the `refused` ones with each `reason` (the app's own address, private hosts),
  the `blocked` ones and, while the person's extension is older than 0.14.0, the allowed hosts a blocked subdomain `closed`; check it before
  opening a site there. On the server browser, `browser_read` `allowed_sites` lists them.
  `unrestricted: true` means any public website may be opened except the `blocked` ones, the app's own address and
  private ones; `allowed` then only names sites saved earlier. A `next_step` about updating the person's extension
  then means that an older one opens only those named sites.
- Under `page` the browser runs inside the app on the person's device: `status` gives `app_page_open`,
  whether the person has the app (or the agent's chat on a website) open so that it can work, a `next_step` when not, and its `sites`.
  In the first seconds of a run it can still be false with the app open: try browser_read once, it waits for the page, before
  you end your turn and ask the person.
  It takes the same calls as the own browser, below, and never chooses another browser instead.
- `page_server` is `page` until the person closes the app; then the run goes on in the server browser until it ends or they bring it back.
  `own_server` is the same for the person's own browser: `own` until that browser is closed or out of reach.
- `use` with `browser` and `reason`: choose this chat's browser. Only under the `both` setting, and
  only until the person chooses it themselves in the chat; then it is refused until they pick
  "let the agent choose". The person sees your reason.
- Under `both`, every browser call is refused, with nothing done, until a browser is chosen.
- A call decided for one browser never runs in the other: after a switch, call the tool again.
- In the person's own browser: browser_read tabs, open, navigate, read, scroll, close and
  browser_input click, type, press work, targeting elements by `ref` from the last read (no CSS
  selectors). Sign-in, vault entries, browser_test and browser_record are not available there yet.
  Automations, outside agents and visitors without an account never use the own browser.
- browser_status itself works only in the person's own chat, for people with an account: it is
  refused in automations, webhooks, agent messages, for outside agents and for visitors.
