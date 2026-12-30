---
status: current
summary: The Shop ability: an agent's own Shopify or WooCommerce shop, product search, the shop's payment link, a customer's own order status and their refund request to staff; connection storage and its secret
covers: crates/modules/accounts/src/email.rs, crates/modules/shop/*, crates/modules/shop/src/*, crates/modules/shop/host/*, crates/modules/shop/host/src/*, abilities/Commerce/shop/*, web/pages/agent/abilities/shop.js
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
| `shop_order` | `order_number` (letters, digits, `#` and `-`, at most 30 characters), `email` (optional when signed in with it verified) | one order: number, state, payment, refund (none, partly refunded, refunded), delivery; items and tracking only for its verified owner (below) | read |
| `shop_refund_request` | `order_number` (as `shop_order`), `amount` (a plain number), `currency` (optional), `reason` (the customer's words, at most 1,000 characters) | whether staff were asked, the order number, the amount and whether it was checked against the order, a fixed text to say | write, critical: asks staff; never refunds (below) |

All four are allowed at every level by default. The ability itself starts off, like every other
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

## Refund requests (`shop_refund_request`)

The agent never refunds. A signed-in customer's request goes to the agent's staff, who decide
and make any refund in the shop itself; the agent then reads the order with `shop_order` to tell
the customer. Decided on the server (`crates/modules/shop/src/refunds.rs` and the adapter in
`abilities/Commerce/shop/tools/shared/shop.rs`):

- **Only the asker's own order.** The order's email must be the verified address of the person
  who asked (`host.actor()`), whoever owns the chat; a typed address is not taken. A wrong number,
  somebody else's order, an order with no email and a person with no verified address (a guest,
  or an address not verified) all get one answer, which points to `/login`. A try is taken from
  the same per-person record as `shop_order` before the shop is asked and given back unless the
  order did not match, so the two tools together allow 5 failed look-ups an hour; with no
  verified address the shop is not asked and no try is taken.
- **The amount** is checked against the order only when the shop says it was paid (paid, partly
  or fully refunded since) and gives its total and refunds in the currency the customer paid in
  (Shopify `totalPriceSet` and `totalRefundedSet` as `presentmentMoney`, both in one currency;
  WooCommerce `total`, `currency` and the sum of `refunds`): above zero, that currency (a named
  other currency is refused), at most what is left. A partly paid order, one whose payment the
  shop does not name, or one without clear amounts is passed on as asked and marked so, never as
  checked. An order the shop shows as never paid (pending, authorized only, voided, expired,
  failed, on hold) gets a fixed answer that the shop shows no payment, and one shown as fully
  refunded that it is; neither files a request.
- **What staff read** is one fixed text of at most 300 characters, the request's reason: "Refund
  request: order …, amount (checked against the order, or amount asked). Customer's own words:
  "…"". The order number and amount always come first and whole; the customer's words follow on
  one line (line breaks, control and invisible formatting characters become spaces, double quotes
  single ones), cut to the room left.
- **How staff are asked:** the chat's request for help, as `request_human` asks
  ([shared-conversations.md](shared-conversations.md), "Staff in a chat"). So the alerts in the
  app and on devices, the one reminder after `help_reminder_hours` (24) and the end after
  `help_open_days` (7), with its line in the chat, are that request's. Staff read the text before
  they join; the phone notification stays "Someone in a chat asks for a person." In a private
  chat a card first asks the chat's owner, showing the text as the reason; on "Not now" nothing
  is sent. Nothing about the refund is approved in the chat.
- **One request per chat.** Before asking, an open request of the chat is read: one carrying this
  very text is this refund's (a repeat of the call) and its real state is told; any other files
  nothing, with its own answer for a card still waiting for the chat owner (the team has not been
  told), for the team asked with nobody in yet, and for someone already joined, each saying the
  refund details were not added and should be written in the chat. After asking, the stored
  request is read back, and the request counts as passed on only when it carries this text.
  A request past its `help_open_days` still counts as open for up to an hour, until the hourly
  pass (`help_alerts::pass`) ends it as expired.
- **Nothing filed** when the agent does not allow help requests or has nobody to alert, the chat
  asked too often today, there is no working connection, the connection cannot read orders, or the
  shop cannot be reached; each has its fixed answer.
- **Shared chats.** Everyone in the chat sees the result. When anyone else is or was in it, the
  result holds the order number, the amount as the asker wrote it and the fixed answer, never
  whether the amount was checked; a too-large amount is refused without naming what is left. The
  answers about a never-paid or fully refunded order do show that state, as `shop_order`'s short
  status does. The text with the reason goes only to the chat's owner and staff, so in a chat the
  asker does not own its owner reads the asker's order number and amount.

## Shopify

The owner creates an app in Shopify's Dev Dashboard, in their own organization, gives it read
access to products, discounts and orders, installs it on the shop and enters its client ID and secret
with the shop's own `<name>.myshopify.com` address (any other address is refused, so the
secret only goes to Shopify).
WebAgent exchanges them for an access token (client credentials grant,
`POST /admin/oauth/access_token`, about 24 hours), kept in the process's memory by secret
reference and renewed 10 minutes early; a refused token is forgotten. Products, variant prices
and the code's status (`codeDiscountNodeByCode`, ACTIVE only, asked separately) are read with
the Admin GraphQL API (version `2026-10`). A missing permission (Shopify answers ACCESS_DENIED)
gets its own message naming "read products", "read discounts" or "read orders" (and, for an
order's email, the protected customer data access below); without the discounts
permission a sale still works, with the code left out. The payment link is the cart link
`https://<shop>/cart/<variant>:<quantity>,…?discount=<code>`.

## Order status (`shop_order`)

Who may see what is decided on the server (`crates/modules/shop/src/orders.rs`), never by the
model:

- **Short status** (state, payment, refund, delivery) needs the exact order number and the
  order's email address: the one the customer types, or the signed-in person's verified address.
- **Items and tracking** only when the signed-in person's verified address is the order's. The
  address is read on the server (`verified_email` in `crates/modules/accounts/src/email.rs`:
  verified and active accounts only, guests have none), compared there and never shown.
- **Shared chats.** Everyone in a chat sees a tool's result, and a run started by another
  participant acts for that participant (`host.actor()`). So the verified address is used only
  when the person who asked is the chat's owner and nobody else joined, wrote or came in as staff
  (the session's people record and the shared-chat directory); anything that cannot be read
  counts as shared. In a shared chat there are never items or tracking, and the short status
  needs a typed email.
- **No address or phone ever.** The shop is asked only for the fields used (Shopify's query
  names no address, phone or customer; WooCommerce's `_fields` asks for `billing.email` of the
  billing block, and for the line items whole, because WordPress filters nested fields only
  inside keyed objects and `line_items.name` would return an empty list; WooCommerce itself puts
  no address or phone in a line item, and only its name and quantity are read),
  and nothing else in an answer is read.
- **Order numbers.** Letters, digits, `#` and `-`, at most 30 characters (so the Shopify search
  text holds no operator of the customer's). They are compared without case, `#` and `-`; plain
  digits also match a shop number with a prefix or suffix (`1001` finds `ACME1001`, when Shopify's
  search returns it). Plain digits are searched as Shopify's `#<digits>`, a lettered number as
  typed.
- **The same answer** ("No order matches that order number and email address.") for an order
  that is not there, a wrong address and a near-miss number. An order found with no email
  address gets the same answer but is not counted as a failed try.
- **Few tries.** A try is taken before the shop is asked, one write per record (so look-ups made
  together cannot all pass one check), and given back when the order matched or the shop could
  not answer; only a mismatch keeps it. Counted for one hour in the application store: 5 per
  person; with a typed email also 5 per order email at this agent (stored only as a SHA-256
  digest that includes the agent) and 30 per agent. A look-up by the person's own verified
  address alone counts only against that person, because it can only show their own orders. At a
  limit, look-ups stop with "Too many order look-ups…" until the hour ends. Each record carries
  its own key, and at most once an hour a look-up first removes the records whose hour ended
  (`tries::sweep`), so records left by mismatches do not pile up.

Both shops are also asked for the order's total, currency and refunds, used only by refund
requests (above) and never shown by `shop_order`.

Shopify reads orders with the Admin GraphQL API (`orders(query: "name:…")`), so the owner's app
needs the "read orders" permission too; without it the tool says so. An order's email is
protected customer data (the email field group, level 2): the owner requests "Protected customer
data access" with the email field in the Dev Dashboard (the app's Settings, Access requests);
Shopify documents that custom apps get it at once, without review. Without it Shopify answers
with an error such as "This app is not approved to use the email field" and the field null; the
tool then names the missing access (owner-side problem, not counted as a try). Whether a real
shop answers exactly so is not yet proven: only a real shop can show it. Shopify shows
only the last 60 days of orders without the separate "read all orders" permission. WooCommerce
reads `/wp-json/wc/v3/orders/<number>` with the owner's read-only REST API key (HTTP Basic, over
https only); without a key the tool says one is needed and a refused key is "refused". Only
WooCommerce's own `woocommerce_rest_shop_order_invalid_id` means "no order matches"; any other
400 or 404 (such as `rest_no_route` with plain permalinks) is a shop problem the tool names, not a
counted try. WooCommerce finds an order by its id, so shops whose plugin gives orders another
number than the order id (or a number with letters) are not found. WooCommerce itself keeps no tracking numbers, so none are
shown for it.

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

Requests go through the shared guarded web client (`crates/web-egress`): https and IPv4
only, a host whose every IPv4 address is public, pinned to those addresses, no proxy, no
redirect, 8 seconds and 512 KiB per answer. The shop's host is the only one ever called. Errors
never name the address, the secret or the shop's own error text. A shop with only IPv6
addresses cannot be connected ("address refused").

## The connection

One shop per agent, entered only on the Shop ability's page on the agent's Abilities page,
by the agent's owner or one of its operators (`can_manage`), never by a tool, a chat or a
credential request. It is the same at every capability level, so the page's level picker never
locks the form (the page always has a level picked); switching the shop software empties both
key fields, so a key typed for one is never sent for the other. Routes, under `/api/v3`,
signed-in callers who may manage the agent only:

| Route | Does |
| --- | --- |
| `GET /agents/{id}/shop` | the connection without its secret: software, address, on/off, ticked codes, whether a secret is stored, revision |
| `PUT /agents/{id}/shop` | save: `expected_revision`, `connection` (`kind`, `address`, `enabled`, `offered_codes`), `client_id` and `client_secret` together or neither (Shopify: the app's client ID and secret; WooCommerce: the optional read-only REST API key and secret) |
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
  connection. A change to Shopify, or to another Shopify address, without a new secret is
  refused; a change to WooCommerce, or to another WooCommerce address, without a key saves and
  deletes the old record (its read key is optional). A new secret replaces the old record, which
  is deleted.
- **Recorded.** Every save and removal is checked against `expected_revision` in one write and
  recorded as `agent:<id>:shop_audit:<revision>` with who made it. Running chats of the agent
  stop when the shop software, address or secret changes, or the connection is switched off or
  removed; other changes (codes, switching on) need no stop, because every tool call reads the
  connection fresh.
- **Product links.** A product page link is shown only when it is a plain https address of
  at most 1,000 characters; otherwise it is left out rather than cut.
- **The address.** Only a plain https host name: no user, port, path, query or fragment; for
  Shopify only `<name>.myshopify.com`.
- **WooCommerce keys** are optional: a read-only REST API key (consumer key and secret, both or
  neither), stored like the Shopify secret and tied to its address, used only for order look-ups.
  A new Shopify address needs the secret again; a change to WooCommerce, or to another
  WooCommerce address, without a key drops the old one (its stored record is deleted).

## Not in this release

Refunds are made by the owner or an operator in the shop itself; the app never makes them
(`docs/roadmap-deferred/owner-approved-refunds.md`). No email about a waiting request yet.
