# manage_widget_triggers

## Usage

- Reads or replaces the agent's website widget trigger rules (docs/widget-triggers.md). `read`
  first: it returns `revision` and `rules`; `save` sends `request:
  {expected_revision, rules, remove_rules?}` and replaces every rule (keep the ones you are not
  changing). Name each stored rule you leave out in `remove_rules`, only when the user asked to
  delete it; otherwise nothing is saved. Saving needs agent administration and asks for approval by default.
- A rule: `{id, event, template}` plus optional `fields` (`[{name, kind: text|number,
  max_length}]`; only declared fields reach the text, `{{name}}` in the template uses one),
  `text` (`template` or `agent`, with `guidance`), `lifetime` (`page`, `visit` or `days` with `days`),
  `cooldown_seconds`, `once_per_visitor`, and `match` for rules that need no site code:
  `{on: click|view, selector?, text?}`, `{on: load, url}`, `{on: datalayer, datalayer_event}`.
- Ids, event and field names are 1-64 of a-z 0-9 _ - . . Templates are 1-280 characters and
  public (the widget serves them), so never put secrets in a rule.
- For a site you can read (repository or server access through other abilities): prefer
  `data-wa-trigger="event"` / `data-wa-view="event"` attributes with `data-wa-<field>` data, or a
  `WebAgentWidget.trigger('event', {...})` call for business events (cart, checkout); use
  `match` selectors only when the site cannot be changed, since layout changes break them.
- A suggestion is sent only when the visitor taps it; no rule sends a message by itself.
  Rules saved earlier may still carry `mode`: remove it before saving.
