# browser_test

Page testing in the private server browser: screen sizes, on-screen keyboard, dark mode and
reduced motion, element sizes and positions, painted colours, load timing, DOM changes,
animations, and previews of this conversation's pages. A development tool: off for every new
agent until its owner switches it on for a level. Open and read pages with `browser_read`.

## First call

| action | key arguments | returns |
| --- | --- | --- |
| screen_size | preset | sets the page size (phone, tablet, desktop); navigate again afterwards |
| keyboard | height | focused |
| display_preferences | color_scheme, reduced_motion | sets dark mode and reduced motion; navigate again afterwards |
| measure | selector, offset, styles | checks, elements, next_offset |
| pixels | points or selector | rendered colours |
| performance | - | load milestones, layout_shift_score, long tasks |
| mutations | selector, duration_ms | change counts, most changed elements |
| animations | selector | animation and transition state and timing |
| preview | variant, preview_session | url (path only), ready, sample_data |
| script | steps | test and read steps in order; optional screenshot per step |

## Rules

- Same browser as `browser_read`: sizes and display settings stay for the chat's browser;
  navigate again after changing them.
- Planned, not offered yet: in the person's own browser, measure, pixels, performance, mutations and
  animations in Chrome and Firefox; screen_size, keyboard (Android style: a shorter screen) and
  display_preferences in Chrome only. These are put back when the person takes over, the tab leaves
  the sites, after 5 idle minutes or at unlink; the next result says so in `settings_undone`.
- A `script` may mix these actions with `browser_read` steps (navigate, read, wait_for,
  screenshot); read steps run when `browser_read` would run without asking, or when it asks and the person
  approved this script call. Input steps
  belong in `browser_input`, sign-in steps in `browser_sign_in`.
- Page previews are switched off for now (`preview_unavailable`). Once on: `screen_size`, then
  `preview` with the variant, then `browser_read` `read` and a labelled `screenshot`; repeat for
  the other width. Each `preview` starts a fresh browser that reaches only that preview.
  `preview_not_found`: check the variant's name and `preview_session`.
- `measure` returns checks first, then 20 elements; `styles` adds computed CSS at 5 per call.
- `pixels` reads what is actually painted; masked inputs read as #555555.
