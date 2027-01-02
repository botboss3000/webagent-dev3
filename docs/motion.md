---
status: current
summary: One shared speed and curve for everything that opens, slides or unfolds in the pages, tuned in config/web/motion.json
covers: config/web/motion.json, web/components/motion/motion.js
---

# Shared motion

Everything that opens, slides or unfolds moves at one speed and along one curve, set in
`config/web/motion.json` and read when a page loads:

| Setting | Meaning | Now |
|---|---|---|
| `speed_ms` | how long opening takes | 250 |
| `closing_faster_percent` | how much less time closing takes | 20 (200 ms) |
| `start_percent` | how gently it sets off; 0 is full speed at once | 0 |
| `stop_percent` | how long and soft the stop is | 90 |

`web/components/motion/motion.js` turns them into a curve that never overshoots. A missing or impossible
value keeps its default.

- **Styles** use `--motion-open`, `--motion-close` and `--motion-ease`. Their defaults are in
  `web/shell/tokens.css`; a test compares them with the script's own
  defaults. The file's values replace them, so it alone needs changing to tune the motion. A transition takes the time of the state it goes to: the closed rule
  has `--motion-close`, the open one `--motion-open`.
- **Scripts** ask `motion()` for `openMs`, `closeMs` and `easing`. `unfold(body, open)`, called after the
  change itself, lets a row that opens in place grow or shrink; it resolves once the row rests, so what a
  closed row held can go then. A closing row can't be pressed or reached with the keyboard.

It is used by the shelves, bottom sheets and phone sidebar (`web/components/shelf/`), the desktop sidebar's
width, groups and account section, the session list's section headings (`web/chat/session/row-motion.js`),
the height and steps of the Chat options sheet, the Chat designer's sheet, the slide toggle's mark, the rolling number's digits, and rows that open in place (expand list, data table,
model table, modes, settings rows, rows on the Account page and inside an ability, the Capacity page's sections;
one opened there by its tile is open at once, as the page scrolls to it). On the Sessions page a section's rows come out
of its heading as in the shelf; closed, they go at once and the rest moves up.

Separate on purpose: button presses (`config/web/press.json`), stretching and springing back
(`config/web/rubber-band.json`), the phone's switch between page and chat, menus, and the landing page. With reduced motion
on the device nothing moves: `web/shell/tokens.css` then makes both durations 0, whatever the file says.
