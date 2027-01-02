---
status: living
summary: The standard interface components: which one to use for what, how the app and the chat share them, when a new one is justified, which ones the build auditor holds a release for, and what is being merged
covers: web/**
---

# Interface components

One set of components serves the app's pages and the chat. The app and the chat differ in look, not
in parts: the chat paints from the agent's configuration (`docs/web-chat-config.md`), a page paints
from the app's tokens (`web/shell/tokens.css`) and takes only the open chat's colours.

- **Inventory:** `web/components/components.js`, one entry per folder in `web/components/`.
- **Components page:** `/app#/admin/components` draws each entry live, with its options, what will
  replace it and where the app uses it. The places are read from the app's own files
  (`web/admin/pages/components/component-usage.js`), so nobody keeps that list by hand. The page, its
  live examples and its tests share one folder, `web/admin/pages/components/`; there is no
  second page for tests.
- **Live examples:** `samples.js` draws the shared components, `chat-parts.js` every button, field and message
  of the chat with the chat's own code in a made-up chat, `chat-panels.js` its question and approval cards, and
  `notifications-demo.js` each kind of notification as a pop-up and on a device, and `sign-in-demo.js` every screen that asks
  a person to sign in or keeps them out. A new sign-in screen gets its example there.
  Choices over an example switch between its looks. A chat part also has the Chat designer's own list of
  settings under it (`part-options.js`), so a setting added there appears here by itself; nothing is saved.
  An example must change nothing outside its card: code that looks for a chat on the whole page must leave
  out what is inside `[data-chat-preview]`.
- **Tests:** in that folder, `component-usage.test.mjs` (inventory), `chat-kinds.test.mjs` (every kind of message,
  question and approval card in the chat's own code has an example) and `components.browser.test.mjs` (the page itself). A browser test that needs a live example opens this page through `__fixtures__/page-fixture.mjs`, which takes
  the frame and the style list from `web/index.html`. `tests/test_components_guide.py` checks this guide against the
  inventory.

## Which one to use

"Standard" means the shared version is ready: use it, and the build auditor holds a release that
makes another. "Being built" means a better shared version is on its way: use what is there now
where it fits, and a page-made one is a follow-up, not a hold.

| Need | Use | State |
| --- | --- | --- |
| Ask yes or no, one text, or a choice | `confirm-dialog` | Standard |
| A panel sliding in from a screen edge | `shelf` | Standard |
| Help beside a label | `tooltip` | Standard |
| An icon | `icon` | Standard |
| An agent's picture or letter | `agent-avatar` | Standard |
| A switch, menu, text or number input, and the setting row around it | `config-controls`, `config-rows` | Standard |
| Pick a colour (shade, hue, hex) instead of the browser's colour dialog | `colour-picker` | Standard |
| Cards or blocks lined up across and down, or under each other | `grid` | Standard |
| A box around one idea, a box to press, a number with its label | `card` | Standard |
| A button, or a link that looks like one | `button` | Standard |
| Rows of one thing each, rows that open in place | `list` | Standard |
| Setting categories, each opening its own page | `subpage-list` | Standard |
| Tasks or steps with their state | `expand-list` | Standard |
| A floating panel or menu | `popover` | Standard |
| Cards that pop up in a corner | `notice-stack` | Standard |
| Filter or search a list | `search-field` | Standard |
| Find a setting on a page of settings | `page-search` | Standard |
| A table of data, with a fixed main column and last column and side scrolling for the rest | `data-table` | Standard |
| A dropdown opened from a select, joined to its field | `select-list` | Standard |
| A view's own narrow-width split (500 px), even beside an open chat | `narrow` | Standard |
| Save a whole page's changes at once, with a list to undo each | `save-pill` | Standard |

An entry with `mergesInto` in the inventory will become part of the block it names. Use that block for
something new when it already covers the need.

## Grid and card

A `grid` keeps its columns equally wide and the cards of a row equally tall, and measures the space it is
given, so a page needs no width rules of its own for it. Choose how many columns with one option: as many
as fit, at most a number (`--grid-columns`), one (`grid-one`), or shares of twelve (`grid-twelfths`, each
card setting `--span`). Blocks that open and close use `grid-top`. Cards of different heights can stack in columns with
`grid-stacked`, each under the one above it in its column.

A `card` holds one idea and never another card; divide its inside with lines. The page chooses its kind
(plain, `card-action`, `card-number`), its height off the page (`card-flat`, normal, `card-raised`) and,
for a state, its colour (`--card-tone`). The options and markup are listed at the top of
`web/components/grid/grid.css` and `web/components/card/card.css`. Boxes made by hand before this are
moved over page by page. Test: `web/components/grid/grid.browser.test.mjs`.

## Button

Every ordinary button is `btn` with the options listed at the top of `web/components/button/button.css`:
one main action per view is `btn-primary`, one that deletes is `btn-danger`, dense rows use `btn-sm`.
Settings rows, dialogs, chat panels and pages share it. A panel with its own look sets `--btn-radius`,
`--btn-fill` and `--btn-edge` on itself; a page only places its buttons. `createButton`
(`web/components/button/button.js`) makes one with an icon or one that asks for a confirming second
press. The composer's and chat header's round controls take their look from the agent's configuration
and are not this button; rows, tabs and menu entries that can be pressed are not either. A page never styles
a plain button itself.

When you remove something the app draws, remove its styles with it: a test
(`web/admin/pages/components/component-usage.test.mjs`) fails on a style that names nothing the app draws.

## List

A `list` is one frame around rows with a hairline between them, whatever the rows are about; a list of
setting rows (`config-rows`) draws those lines inset 20px from the frame's edges. A row has a
title, an optional hint on its own line below, and one thing at its right: a control, an ability's switch
or a short value. It can be pressed (a `button` or link with `list-row`), or open in place (`list-item`
around the row and a `list-body`). The markup and options are listed at the top of
`web/components/list/list.css`. A setting's row comes from `config-rows`, never written by hand. Rows that
open another page come from `subpage-list`, which draws them larger, without a frame. `expand-list` is for
tasks and steps: its rows carry a state, so it stays a part of its own. A page places its lists and may set
what its rows hold; it does not redraw the frame, lines or text. Test: `web/components/list/list.browser.test.mjs`.

## Fields

Every box to type or choose in is `ac-input` (`web/components/config-controls/config-controls.css`), on an
`input`, a `textarea` or a `select`; `ac-input-sm` is for dense rows and `ac-input-lg` for a form that stands
alone, where its larger text keeps a phone from zooming in. A text to copy, such as an address, is a `code` with
`ac-input ac-input-text`: a field's box around words that can't be typed over. Every field looks the same in a setting row, a
dialog, a table or a form: a `--bg-tint` fill, 6px corners and no border, also in use, when the fill gets stronger (`--field-lit`) on
the field and the list it opens. Switches and choice rows have that soft fill and no border too. A surface with its own look sets `--field-bg`,
`--field-radius` and `--field-area-h` on itself; the chat's panels do. `--field-border` is for a field that has to be marked, such as
one with a refused value. A page only places its fields.

Text of several lines is `createTextArea` (`config-controls.js`), in a setting row `createLongTextRow`: plain text that grows
with what is typed, then scrolls. `defaultText`, what applies while it is empty, stands in it in grey. At its bottom right it counts its characters, and the
limit when it has one (`maxLength`; with `bytes` both are in bytes, for a limit the server checks that way), as a `createRollingNumber` (`web/components/rolling-number`): each digit that changes rolls up as the count
grows and down as it shrinks, and with reduced motion it is there at once. A screen reader hears the count on entering the field. Beside the count, on the same line in the box's corner, is the handle that sets its height. Give
every field its setting's real limit; one without a limit shows only how long its text is. The rich text editor, with its
formatting buttons, is for the administrator's Ability Configuration and for texts that are only read.

In a setting row a dropdown's words, with the list it opens, end at the right. There a dropdown or text field is 260px wide and a number or short text (`createTextRow`
`short`) 120px; in a list narrower than 500px the field drops under its title, unless the list is made `beside` (short titles only), which keeps each dropdown on its title's line, 204px wide. A switch is grey when off,
green when on and flat grey when it cannot be changed; a button with `role="switch"` and `aria-checked`
wearing `.conn-toggle-track` gets the same look. These keep their own: the composer, a name edited in place, the model picker (its box and its list
are one piece), the file editor and its panels, the sign-in screen, first setup and the landing page. Test: `web/components/config-controls/fields.browser.test.mjs`.

A row that opens, such as an agent's skill or tool, is `createBriefRow` (`config-rows.js`): a setting row whose
hint stays on one line until it is pressed. A control that names a state and opens a menu, such as "On request", is
`createStateField` (`config-controls.js`): a dropdown's box in the state's colour, placed as a dropdown is.

Words in a row stay short. A hint or a note is one or two sentences, and leaves out what the title or the choices
already say; a choice is a few words, its effect told in the hint. Keep the warning a person needs before they
change the setting. An ability's own settings, in its `<ability_id>.json`, follow the same rule. This is not for what the agent
reads: a tool's or skill's `description` and the texts it is sent. Test: `tests/test_setting_texts.py`.

A chart that reads the finger leaves an up or down swipe to the page: its area has `touch-action: pan-y`, and it asks
`createChartTouch` (`web/components/models/chart-touch.js`) whether a press is a tap or a sideways move before it shows
anything. Test: `chart-touch.test.mjs` beside it.

A number field with arrows (`createStepper`, or a `createNumberRow`) shows commas, "4,000", also while typing, and
reports the plain number (`config-controls/number-text.js`). Never draw arrows on a field of your own.

The setting rows' other parts, all with the fields' soft fill, 6px corners and no border (`config-controls.js`,
`config-rows.js`); the Chat Designer's panel is made of them:
- `createSlider`: a slider with its number and unit in a small field, for a value that is easier to slide.
- `createSlideToggle` (`web/components/slide-toggle/slide-toggle.js`): one of two or three choices side by side, with a
  mark that slides to the chosen one; `round` is the pill. `createChip`: a word to press in a row of them.
- `createTicks` and `createTickHead`: small boxes in columns, with letters over them.
- `createColourField` (`colour-picker.js`): a field that shows a colour and opens the picker.
- `createConfigGroup`: rows that open in place. `createRowHeading`: a small heading between rows.
- `createValuesRow`: a setting that can have a value per layout, with its ticks, a way back to the app's value and its fields.
- `createOrderRow`: a thing in an order, with arrows to move it and its actions.

A list of short texts, such as starter questions, is `createListRow` (`config-rows.js`): a field for each with a remove
button, and an empty one for the next, which appears once the last is filled, until there are `max`. Its value is an array.
Never make a numbered row for each. A list of web addresses is `createAddressRow`, with the same fields and
`google.com` completed to `https://www.google.com` when its field is left (`web-address.js`). Never ask for addresses in
one text box.

A box to search or filter with is `createSearchField` (`web/components/search-field/search-field.js`): its
magnifier, clear button and Escape are always the same. `page-search` is that field plus finding settings.

## Tables of data

`createDataTable` (`web/components/data-table/data-table.js`) draws every table of data; give it an `id`, so
that it keeps its columns. The main column and the last one stay in place while the rest scrolls between
them. A person moves any other column by dragging its header (on a touch screen after holding it; with the
keyboard, Shift and an arrow key). The order is kept in that browser under the table's `id`, and the button at
the far right of the header puts the usual one back. A table that draws its own rows, as the models table does,
uses `column-order.js` for the same. Tests: `web/components/data-table/data-table.browser.test.mjs` and
`column-order.test.mjs`.

## Headings

Page names, card titles, column headers and other headings start every word with a capital letter, with "&" on the agent pages
for "and": "Members & Access". The title of a single setting inside a card stays a plain sentence.

## Popover and menus

`openPopover` (`web/components/popover/popover.js`) opens every floating panel: it keeps it on the screen and
above a phone's keyboard, closes it, and gives it the look of what opened it. Never place a panel by hand.
A menu inside it uses the `popover-menu` rows listed at the top of the menu part of `popover.css`; a page adds
no row style of its own. One popover is open at a time. With `closeOnScroll` it closes once a scroll moves the row
it belongs to; a scroll elsewhere, such as a chat following a new message, leaves it open. A menu that must sit over an
open popover carries `data-over-popover`, so pressing it does not close the popover. `session-menu` and
`control-popover-panel` are finished pieces built on it. Test: `web/components/popover/popover.browser.test.mjs`.

## Highlighted text

While text on a page is highlighted, the next click or tap only takes the highlight away: it presses,
focuses and opens nothing. `installHighlightRelease` (`web/components/highlight-release/highlight-release.js`)
does this for the app, the website chat and the browser extension's chat, so no
control handles it itself. Dragging from plain text starts a new highlight, a double or triple click still
selects, and scrolling keeps the highlight. Text fields and rich-text editors are left alone. Test:
`web/components/highlight-release/highlight-release.browser.test.mjs`.

## Whose look a floating panel takes

A panel on `<body>` sits outside the page or chat that opened it, so its opener names itself:
`wearLook(panel, opener, kind)` from `web/components/appearance/panel-look.js`. Opened from a chat it
takes that agent's look, from a page the app's. `popover`, `config-controls` dropdowns and `tooltip`
do this themselves; pass `from` (the button or panel that asks) to a `confirm-dialog` opened in a
chat. A `confirm-dialog` with a `signal` closes as refused when that signal aborts. Never guess the look from what was last pressed, and never list a panel's class in the chat
look's rules (`docs/web-chat-config.md`, "Panels outside the chat").

## When a new component is justified

First look for one that does the job, then for one that would with one more option, and add that
option. A new component is right when neither exists and either more than one place needs it or it
holds behaviour worth testing alone. It then ships in one change with:

1. its folder in `web/components/<id>/` (a part only the chat has lives in `web/chat/`, listed in
   `chatComponents`),
2. its inventory entry: `group`, `summary`, `options`, and `classes` when it is styles only,
3. a live example in `web/admin/pages/components/samples.js`, or in `chat-parts.js` beside it for a part of
   the chat. `components.browser.test.mjs` fails for a card without one, for one that breaks while drawing,
   and for a control in `web/chat/controls/registry.js` that no card shows.

Layout that belongs to one page stays in that page's stylesheet. Page styles place a shared
component (its width, its position); they do not restyle its fill, border, corners or shadow.
A change to a component's options changes its entry and example too. A component nothing uses is
deleted with its entry; `web/admin/pages/components/component-usage.test.mjs` fails otherwise.
