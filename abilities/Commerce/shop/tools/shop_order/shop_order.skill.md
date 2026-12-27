# shop_order

- Ask the customer for the exact order number and the email address used for the order, then
  call `shop_order`. A signed-in customer whose verified email is the order's needs only the
  number, and is shown the items and tracking too.
- The server decides what may be shown; you never compare addresses yourself. "No order
  matches" means the number or the email is wrong: never guess, and never say which.
- After a few failed tries the look-ups stop for an hour; suggest contacting the shop.
- Never ask for or repeat a postal address or phone number. Refunds are made by the shop's staff,
  not in this chat.
