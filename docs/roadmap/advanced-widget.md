---
status: planned
summary: Scheduled 2026-12-23. Let an embedded chat widget act on the host site through named actions (scroll, point, fill, follow a link) declared by the site; opening product pages and filling the visitor's cart follow after the first shop release, which uses links only.
---

# Advanced widget: acting on the host site (roadmap)

**Scheduled 2026-12-23** (roadmap build agreed with the user). Build the server side first, then the web side; links the owner lists are included.

**Review 2026-12-20 (session "Roadmapper").** Package for a pilot (scroll, highlight, owner-listed links): `work/roadmap-prs/advanced-widget-pilot/` in the control project.

Status: roadmap, not scheduled (2026-12-11, session "Chat UI configuration restructuring").
Category: feature, security.
Related: chat appearance design (frame growth, host theme mode) is the MVP this builds on.

## Symptom

An embedded chat widget can only talk. It cannot scroll the host page to a section, point at
an element, fill a form field or follow a link for the visitor, so an agent on a customer's
site cannot guide visitors through that site.

## Evidence

- The widget is a cross-origin iframe (`src/api/embed.rs`, `web/chat/widget/`). Browser
  security stops a frame reading or changing its parent page; only a script the site owner
  installs on the host page can.
- A full-page transparent iframe is not a way round this: a frame takes every pointer event in
  its rectangle, so the site would stop being clickable.

## Unknowns

- Which actions site owners actually want first (scroll/highlight is likely enough for a pilot).
- How an agent learns what is on the host page (owner-declared targets vs a read of the page).
- Whether actions need visitor confirmation each time, per session, or never for harmless ones.

## Code locations

- Embed descriptor and widget profile: `src/api/embed.rs`, `config/web/chat/chat-widget.json`.
- Widget mount: `web/chat/widget/`.
- Host loader script (the snippet site owners paste): grows/shrinks the frame for panels in the
  appearance MVP; this feature extends it.

## Proposed fix

Host actions run in the **loader script**, never in the frame, and only from an allow-list the
site owner sets.

1. **Owner opt-in.** The embed configuration (per agent, per allowed site origin) lists the
   enabled actions and, for each, its targets. Nothing is enabled by default.
2. **Named actions only.** Initial set: `scroll_to(target)`, `highlight(target)`,
   `open_link(target)`; later `fill_field(target, value)`, `click(target)`. Targets are
   owner-declared names mapped to selectors in the loader config, or elements the owner marks with
   `data-webagent-target="name"`. The agent never sends a selector or code.
3. **Message channel.** The frame sends `postMessage({type: "webagent:action", id, action,
   target, args})` to the parent; the loader checks the sender is its own frame origin, the
   action and target are enabled, and arguments are within limits, then acts and replies with
   `{id, ok, reason}`.
4. **Agent tool.** A `widget_action` tool available only in widget sessions, listing just the
   enabled actions and targets for that site; results come back as tool results.
5. **Visitor consent.** Actions that change the page (`fill_field`, `click`) show a confirm in
   the widget unless the owner marks them silent; scroll and highlight never need one.
6. **Page awareness (later).** Optional owner-enabled `describe_targets` returns the declared
   targets' visible text so the agent can choose; no general page read.

Alternatives considered: a browser extension (visitors would have to install it; rejected);
letting the agent send selectors or scripts (arbitrary code on a third-party site; rejected).

## Shop actions (after the first shop release)

Asked for by the user on 2026-12-26 and out of scope for the first shop release, which only sends links: a product's page
and the shop's payment page. The other direction exists: the site can tell the widget what the visitor does, such as
adding to the cart (`docs/widget-triggers.md`).

- **`open_product(product)`** opens that product's page in the visitor's own tab. The address comes from the connected
  shop, never from the agent, and must be on the site the widget is embedded in or another address the owner listed.
  The chat has to be there again on the new page.
- **`choose_option(product, option)`** picks a size or color on the product page.
- **`cart_add`, `cart_change`, `cart_remove`** work on the visitor's own cart on the site. They take a product, option and
  quantity known to the connected shop, never a price or a discount.
- **`show_cart`** opens the site's cart. Paying always stays the visitor's own step on the shop's page: no action pays or
  places an order.

How: the loader script runs in the page, so it can use the shop's own cart functions where Shopify or WooCommerce offers
them. For other sites the owner's page would register its own functions for these names. The agent sends only a name and
checked values. Which cart functions each shop offers a page script, and what they need, is still to be checked.

The visitor sees what was added in the chat, with Undo. Open question: whether adding to the cart needs a yes each time or
only when the visitor did not clearly ask for it. If an action isn't available on a page, the agent sends the link instead.

## Acceptance

- With no actions enabled the loader ignores every action message.
- An enabled `scroll_to` with a declared target scrolls the host page; an undeclared target or a
  message from any other origin is refused with a reason.
- A `fill_field` requires visitor confirmation unless marked silent.
- Phone and desktop host pages, both themes.

- Shop actions: a product goes into the visitor's own cart once, also when the message arrives twice; an unknown product, a
  price in the arguments or an address outside the owner's list is refused; without a connected shop none are offered.

## Release lane

Rust (embed configuration, tool, validation) plus web assets (loader, widget): full
`build_deploy`. Loader changes reach sites only when the snippet's loader file is fetched again;
version the loader URL.

## Pitfalls

- Treat every value from the agent as untrusted: no selectors, no HTML, no URLs outside the
  owner's list.
- Host pages change: a declared target missing at run time must fail cleanly.
- Do not widen the frame to the full page to get reach; it blocks the site.
- Keep this separate from host theme colours (another roadmap item).
