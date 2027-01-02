# browser_input

Act on the private server browser: click, type, press one key, touch, wheel, pinch or
hover. Typing vault entries and saving a sign-in are `browser_sign_in`. In the person's own browser (when the agent's
Browser setting chooses it, see `browser_status`) only click, type and press work, by `ref` from the last read
instead of `selector`, and no vault entry is typed. The browser inside the app (setting Browser page) takes the same calls;
there the person may be asked first: `The person did not allow this` means nothing was pressed, so do not try it again.
`The person has control of this tab` means the same: end your turn, and `read` first when you go on.
There a message can carry what the person pointed at, as `browser_page` data: with `ref`, that number works at once in its `tab`,
without a read; when it is refused, read again. With `persons_tab` it is in a tab you can't use: open `url` in your own if you need it.
Read the target first with `browser_read`; input is
`browser_read`'s write counterpart.

## First call

| action | key arguments | returns |
| --- | --- | --- |
| click | selector | target (tag and visible label) |
| type | selector, text | target |
| press | key, selector (optional) | focused |
| touch | selector, dx, dy (optional) | focused, scroll_before/after, gesture |
| wheel | selector, dx, dy | delta, scroll_before/after |
| pinch | selector, dx, dy | spread_before/after |
| hover | selector | hovered |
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
- Fields for a password, one-time code, PIN or card take no literal text here, also when only their label says so or the
  code goes into a row of single boxes: on the server browser use `browser_sign_in` `fill`, if you have
  that tool; inside the app give the person the tab with `browser_read` `your_turn`.
- `touch` and `pinch` need a touch screen (`browser_test` `screen_size` `phone` or `tablet` first).
  `touch` without `dx`/`dy` is a tap; with them it drags. `pinch` starts the fingers
  40 px apart and each travels `dx`/`dy`; positive `dx` zooms in.
- `wheel` fires the page's real wheel handlers; `browser_read` `scroll` moves the
  scroller directly and never fires a wheel event.
- `hover` clicks and focuses nothing; `browser_test` `measure` `styles` shows the effect.
- A failed input did nothing; an uncertain one may have. Read before repeating it.
- Do not guess selectors: `browser_read` `read` without a selector lists the page's areas,
  and `browser_test` `measure` of a broad one (`button`, `[role]`) shows each element's
  label; then target it by label. App list rows are buttons labelled
  "Open <name>" (`button[aria-label="Open Task Progress"]`).

For a known sequence, use one `script` call: up to 20 steps run in order in one
call and are approved once. Steps may be this tool's actions or `browser_read`
actions (`browser_test` actions when `browser_test` would run without asking, or asks and the person
approved this script, never when it is off;
sign-in steps never); add `"screenshot": true` to a step for an image. A failed step stops the
script and returns a screenshot of that moment.
