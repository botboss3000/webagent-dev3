---
id: shop_checkout
title: Give the customer the shop's payment link
when_to_use: The customer has chosen what to buy.
default_mode: on_request
owner_tier: [plus, administrator]
keywords: buy, checkout, pay, cart, discount, code
---

# shop_checkout: the payment link

- Give `lines` (variant ids from `shop_products` and quantities) and at most one `code`: one the
  customer named, or one of `codes_to_offer` when they asked about a discount. You never set a
  price or a discount; the shop does.
- A code the owner did not allow is not used; say the customer can type it on the payment page.
- `code_in_link` only means the code is in the link: the payment page shows whether it applies
  and how much it takes off. Say so; never promise an amount.
- Answer with the `payment_link` to open in a new window and the `subtotal` (goods before any
  discount), and say that discounts, tax and shipping are shown, and may still change, on the
  shop's payment page.
- Nothing is bought until the customer pays there. Never ask for card details in the chat.
