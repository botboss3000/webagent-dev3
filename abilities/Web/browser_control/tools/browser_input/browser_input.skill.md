# browser_input

Act on the private server browser: click, type, press one key, touch, wheel, pinch,
hover, or save the site's sign-in. It is not the user's own browser (that is the
Browser Extension ability). Read the target first with `browser_read`; input is
`browser_read`'s write counterpart.

## First call

| action | key arguments | returns |
| --- | --- | --- |
| click | selector | target (tag and visible label) |
| type | selector, text or vault, totp | target |
| press | key, selector (optional) | focused |
| touch | selector, dx, dy (optional) | focused, scroll_before/after, gesture |
| wheel | selector, dx, dy | delta, scroll_before/after |
| pinch | selector, dx, dy | spread_before/after |
| hover | selector | hovered |
| save_login | origin | saved sign-in |
| script | steps | steps run in order; optional screenshot per step |

## Workflow

1. `browser_read` the region you will act on (navigate first if needed).
2. Act with one input.
3. `browser_read` again to confirm.

## Rules

- Each click, type, press, touch, wheel, pinch or hover needs a `browser_read` read
  under 120 seconds old, on the same URL, whose region (its selector or the whole
  body) contains the target. Each input uses up that read. Live timestamps elsewhere
  do not matter.
- Password and credential fields take only a `vault` entry, never literal text.
  `vault` types into a sign-in field (user name, email, password or one-time code)
  on the entry's own https site; you never see the value. With `totp: true` the
  entry is an authenticator secret and its current 6-digit code is typed.
- `touch` and `pinch` need a touch screen (`screen_size` `phone` or `tablet` first).
  `touch` without `dx`/`dy` is a tap; with them it drags. `pinch` starts the fingers
  40 px apart and each travels `dx`/`dy`; positive `dx` zooms in.
- `wheel` fires the page's real wheel handlers; `browser_read` `scroll` moves the
  scroller directly and never fires a wheel event.
- `hover` clicks and focuses nothing; read `measure` `styles` to see the effect.
- `save_login` runs only once the page shows the user signed in; it saves the
  site's cookies and the steps since the last navigate, after approval.
- A failed input did nothing; an uncertain one may have. Read before repeating it.
- Do not guess selectors: `browser_read` `measure` a broad one (`button`, `[role]`) to see
  each element's label, then target it by label. App list rows are buttons labelled
  "Open <name>" (`button[aria-label="Open Task Progress"]`).

For a known sequence, use one `script` call: up to 20 steps run in order in one
call and are approved once. Steps may be this tool's actions or `browser_read`
actions; add `"screenshot": true` to a step for an image. A failed step stops the
script and returns a screenshot of that moment.
