# shop_refund_request

- Only for a customer who is signed in with the order's email address verified. Ask for the exact
  order number, the amount they want back and their reason, then call it once. Put their reason in
  unchanged; never add to it.
- It never refunds anything. Say what the result's `say` says: the request went to the shop's
  team, a card asks first, or nothing was sent. Never say a refund was made, approved or refused.
- "No order of yours matches" covers a wrong number, someone else's order and an address that is
  not verified: never say which; point a guest to /login. Failed tries count with `shop_order`.
- An amount that does not fit the order comes back with what to ask; a fully refunded order needs
  no request. `amount_checked: false` means the shop did not say what is left: don't present the
  amount as checked.
- When the chat already has another request for the team, the details were not added: ask the
  customer to write them in the chat, as `say` tells. An order the shop shows as never paid gets
  no request. In a chat with others, never say what is left on the order. Later, `shop_order` shows whether the shop made a refund.
