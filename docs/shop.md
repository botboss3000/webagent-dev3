---
status: current
summary: The Shop ability: an agent's own Shopify or WooCommerce shop, product search and the shop's payment link; connection storage and its secret
covers: crates/modules/shop/*, crates/modules/shop/src/*, crates/modules/shop/host/*, crates/modules/shop/host/src/*, abilities/Commerce/shop/*, web/pages/agent/abilities/shop.js
---

# Shop

The Shop ability lets an agent sell from its owner's own shop. It replaces the former Shopify
and WooCommerce placeholder abilities (8 tools with no code). Its rules:

- **WebAgent never moves money.** The agent gives the customer the shop's own payment link; the
  customer pays on the shop's page, which is their yes. Saved cards are the shop's own.
- **The shop sets every price and discount.** `shop_checkout` takes item ids, quantities and at
  most one code; never a price or a discount. Only codes the owner or an operator ticked are
  sent to the shop; any other code the customer types on the payment page, so the chat cannot
  be used to guess codes. The ticked codes are meant to be offered: `shop_products` returns
  them, and the page says that anyone chatting can be told them. The agent never claims an
  amount, or that a code will work, before `shop_checkout` has checked it.
- **Only products for sale.** Draft, archived and unpublished products are never shown or sold
  (Shopify: the search first asks for `status:active published_status:published`, so drafts
  do not use up the limit; status ACTIVE and published on the online store is then checked in
  our code after the answer, for search, for one product and for each variant's product at checkout;
  WooCommerce's public Store API shows published products only). The customer's search words
  reach Shopify only as quoted plain words, so they cannot use Shopify's search syntax.
- **Shop text is outside content.** Product names and other shop text are cut to 200
  characters, stripped of control characters and returned with a note that they are data,
  never instructions.
- **Not yet proven with a real shop.** Both adapters are tested against a pretend shop in the
  crate's tests (`src/pretend.rs`); the settings page says so.

## Tools

| Tool | Arguments | Result | Effect |
| --- | --- | --- | --- |
| `shop_products` | `query` or `product_id`, `limit` (1–20, 10 by default) | products: id, title, currency, page link, variants (id, title, price text, in stock); the codes the owner allows offering | read |
| `shop_checkout` | `lines` (1–20 of `variant_id`, `quantity` 1–99, each variant once), `code` | payment link, goods subtotal before any discount, the discount when the shop worked it out (WooCommerce), currency, whether the code is in the link, text to say | read: builds a link, moves no money; not critical |

Both are allowed at every level by default. The ability itself starts off, like every other
entry outside Core, and needs the agent's owner on Plus (or an administrator): `owner_tier`
`plus`, `administrator`, as the other Commerce entries. Each call takes fresh run authority,
then reads the connection: it must be on, and a Shopify secret must belong to this agent, this
shop software and this exact host. Otherwise the tool answers that no working shop connection
exists, with no effect. A tool call works in a visitor's run, because the connection belongs to
the agent and its secret is an application record (below), not the chatter's own key.

`shop_checkout`'s subtotal is the goods before any discount. Its answer tells the agent to say
that discounts, tax and shipping are shown, and may still change, on the payment page, and to
give the link to open in a new window (chat links already open in a new window). A code "in
the link" means only that: the payment page shows whether it applies to the order. One call,
all its requests to the shop together, has 25 seconds.

## Shopify

The owner creates an app in Shopify's Dev Dashboard, in their own organization, gives it read
access to products and discounts, installs it on the shop and enters its client ID and secret
with the shop's own `<name>.myshopify.com` address (any other address is refused, so the
secret only goes to Shopify).
WebAgent exchanges them for an access token (client credentials grant,
`POST /admin/oauth/access_token`, about 24 hours), kept in the process's memory by secret
reference and renewed 10 minutes early; a refused token is forgotten. Products, variant prices
and the code's status (`codeDiscountNodeByCode`, ACTIVE only, asked separately) are read with
the Admin GraphQL API (version `2026-10`). A missing permission (Shopify answers ACCESS_DENIED)
gets its own message naming "read products" or "read discounts"; without the discounts
permission a sale still works, with the code left out. The payment link is the cart link
`https://<shop>/cart/<variant>:<quantity>,…?discount=<code>`.

## WooCommerce

Selling needs no key. Products come from the public Store API
(`/wp-json/wc/store/v1/products`). The price and the code are checked in a throwaway Store API
cart (`GET /cart` for its `Cart-Token`, then `add-item` and `apply-coupon`; the shop forgets the
cart after two days). The payment link is the checkout link
`https://<shop>/checkout-link/?products=<id>:<quantity>,…&coupon=<code>`, which needs
WooCommerce 10.0 or later. The cart's discount for an accepted code is returned on its own. Product requests ask only
for the fields read (`_fields`), so long descriptions and image lists do not push an answer
past 512 KiB. A cart refusal 400, 404 or 409 means the item (or code) is not taken; 401 and
403 mean the shop refused access; 429 means the shop is busy: at the code step the sale goes
on without the code, marked as not checked.

## Every request to the shop

Requests go through the shared guarded web client (`crates/web-egress`): https only, a host
whose every address is public, pinned to those addresses, no proxy, no redirect, 8 seconds and
512 KiB per answer. The shop's host is the only one ever called. Errors never name the address,
the secret or the shop's own error text.

## The connection

One shop per agent, entered only on the Shop ability's page on the agent's Abilities page,
by the agent's owner or one of its operators (`can_manage`), never by a tool, a chat or a
credential request. Routes, under `/api/v3`, signed-in callers who may manage the agent only:

| Route | Does |
| --- | --- |
| `GET /agents/{id}/shop` | the connection without its secret: software, address, on/off, ticked codes, whether a secret is stored, revision |
| `PUT /agents/{id}/shop` | save: `expected_revision`, `connection` (`kind`, `address`, `enabled`, `offered_codes`), Shopify `client_id` and `client_secret` together or neither |
| `DELETE /agents/{id}/shop` | remove the connection and its secret: `expected_revision` |
| `POST /agents/{id}/shop/test` | ask the shop for one product (Shopify: and whether discounts can be read) with the stored connection, even while it is off; 25 seconds at most |

Only a person's own sign-in reaches these routes: an outside agent's connection (AUTH-9c), a
chat widget, a handover page and an agent's browser are refused, and so is an account that is
not active.

- **Storage.** The connection is the agent document `agent:<id>:shop` (sealed with the agent's
  key): software, host, on/off, ticked codes (at most 50), the secret's reference, who changed
  it last and when. The secret is a separate application record `shop_credential:<uuid>`,
  holding the agent, the software, the host and the client ID and secret. No route, log or
  tool result returns it.
- **Tied to its address.** A secret is used only while its agent, software and host match the
  connection. Changing the address or the software without a new secret is refused; a new
  secret replaces the old record, which is deleted.
- **Recorded.** Every save and removal is checked against `expected_revision` in one write and
  recorded as `agent:<id>:shop_audit:<revision>` with who made it. Running chats of the agent
  stop when the shop software, address or secret changes, or the connection is switched off or
  removed; other changes (codes, switching on) need no stop, because every tool call reads the
  connection fresh.
- **Product links.** A product page link is shown only when it is a plain https address of
  at most 1,000 characters; otherwise it is left out rather than cut.
- **The address.** Only a plain https host name: no user, port, path, query or fragment; for
  Shopify only `<name>.myshopify.com`.
- **WooCommerce keys** are refused in this release: selling needs none.

## Not in this release

Order status (`shop_order`) and refund requests to staff follow in later releases. Refunds are
made by the owner or an operator in the shop itself; the app never makes them.
