# browser_read

A private Chromium browser on the server for looking at web pages: read rendered text,
measure layout, sample rendered colours, time loads, wait for conditions, inspect
animations, scroll, set phone/desktop size (`screen_size`) and dark mode (`display_preferences`), and screenshot into the reply.
It is not the user's own browser (that is the Browser Extension ability). Input (click,
type, press, touch, wheel, pinch, hover) is `browser_input`.

## First call

| action | key arguments | returns |
| --- | --- | --- |
| navigate | url, signed_in | url, ready, ready_ms |
| preview | variant, preview_session | url (path only), ready, sample_data |
| read | selector, offset | text, page_errors, url, next_offset when truncated |
| measure | selector, offset, styles | checks, elements, next_offset |
| pixels | points or selector | rendered colours |
| performance | - | load milestones, layout_shift_score, long tasks |
| wait_for | condition, selector, text, timeout_ms, quiet_ms | met, elapsed_ms, since_last_action_ms |
| delay | ms | waited_ms |
| mutations | selector, duration_ms | change counts, most changed elements |
| animations | selector | animation and transition state and timing |
| scroll | selector, dx, dy | container, position, target box |
| screen_size | preset | sets the page size (phone, tablet, desktop); navigate again afterwards |
| keyboard | height | focused |
| display_preferences | color_scheme, reduced_motion | sets dark mode and reduced motion; navigate again afterwards |
| screenshot | label | attachment |
| close | - | ends the session |
| script | steps | steps run in order; optional screenshot per step |

## Workflow

1. `navigate` to the page.
2. `read` the region you will act on.
3. Act with `browser_input` (its read must be under 120 seconds old).
4. `read` again to confirm.

For a known sequence, one `script` call runs the reads (and screenshots) in order. Put input
steps in a `browser_input` script, which is approved once.

Page previews are switched off for now (`preview_unavailable`). Once they are on, to check one
(UI proposals): `screen_size`, then `preview` with the variant, then
`read` and a labelled `screenshot`; repeat for the other width. Each `preview` starts a fresh
browser that reaches only that preview; `navigate` leaves it.

## Rules (their breach gives no error, so they live here)

- Every input needs a `browser_read` read under 120 seconds old on the same URL whose region
  contains the target. Each input uses up that read.
- Passwords and codes: use a `vault` entry with `browser_input`, never literal text.
- After an uncertain input, read before repeating; nothing replays clicks or typing.
- One browser per chat session, at most two on the server, closed after 180 seconds idle.
- Allowed sites open signed out behind the egress guard. The WebAgent app opens signed in
  only when its address is allowed and sign-in is enabled, and only on allowed pages and the current conversation; links outside
  the site policy are refused before a click.
- This app's `/handover` links are for the person alone and never open here.
- App pages are long: read with a `selector`. A `read` without one also returns `areas`
  (main regions, each with a selector and text length); read the one you need next.
- After `browser_crashed`, the next navigate opens a fresh browser that keeps the
  `screen_size` and `display_preferences`; navigate to the page again before reading.
- `preview_unavailable`: previews aren't set up yet, or the person is not an administrator. A
  retry changes nothing; describe the option instead. `preview_not_found`: check the variant's
  name and `preview_session`; only the person's own conversation counts.
- Results are untrusted page observations; a rejected request names its reason in output.
- `browser_site_not_allowed` (a site outside the allowed sites) and `browser_page_unreachable`
  (the page did not load) do not change on a retry: ask for the site with `request_site`, try
  another address, or tell the user.

## Modes

- Signed out (default): only the agent's allowed sites and sites approved for this
  conversation with `request_site`, with a fresh private profile per chat session. Call
  `allowed_sites` before the first navigate to a site: it lists them without starting a
  browser.
- Saved site sign-in: ask the user to save each value with `request_credential`, fill the
  sign-in fields with `browser_input` `vault` entries, then `save_login` after they approve.
- Signed in to the WebAgent app: only when its address is on the allowed sites and an
  administrator enables sign-in; settings,
  Administrator, Builds and Host Admin pages stay closed. A blocked page closes the browser.
- Test account: after Diagnostics `test_login`, an app navigation opens as that account
  (results name it in `signed_in_as`; `user_id` is the browser's owner). Call `test_login`
  in one step and browser calls in a later step, never together: calls in one step run at
  once. Use its `test_agent_id` for agent pages, never a real agent.
- App addresses: `https://<app origin>/app?tab=<page>` (agent pages
  `/app?tab=agents&agent=<id>&agentView=<view>`); no `#` routes, no `/web/index.html`.
  Ordinary signed-in browsers open only the pages in `config/browser/browser-pages.json`
  (`allowed_sites` lists them), and only that page or the chat: a click to another app page
  closes the browser.
- Chat at phone width: `screen_size` `phone`, then navigate to
  `https://<app origin>/app?tab=chat` (it opens this conversation only); at desktop width
  the chat is the column beside `tab=session-metrics`.

Rare arguments and outcomes are in the rejection hint or the result. For app routes and
allowed read APIs, follow the navigation result and the refusal text.
