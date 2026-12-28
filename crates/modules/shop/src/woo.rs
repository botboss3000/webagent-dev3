//! WooCommerce: selling needs no key. Products come from the shop's public Store API; a price
//! and a code are checked in a throwaway Store API cart (the shop forgets it after two days);
//! the payment link is the shop's checkout link (WooCommerce 10.0 or later).
use crate::{
    address, bounded, json_of, money, HeaderMap, Line, Problem, Product, Quote, Request, Shop,
    Transport, Variant, MAX_VARIANTS,
};
use serde_json::{json, Value};

const STORE: &str = "/wp-json/wc/store/v1";
/// Only the product fields we read (WordPress REST `_fields`), so descriptions and images do
/// not push an answer past `MAX_ANSWER`.
const FIELDS: &str = "id,name,permalink,prices,is_in_stock,is_purchasable,variations";

fn get(shop: &Shop, path: &str) -> Result<Request, Problem> {
    let mut headers = HeaderMap::new();
    headers.insert("accept", "application/json".parse().unwrap());
    Ok(Request {
        post: false,
        url: address(shop, path)?,
        headers,
        body: Vec::new(),
    })
}

/// A Store API price (smallest units as text) written as a decimal, with its currency.
fn price(prices: &Value) -> Option<(String, String)> {
    let currency = prices["currency_code"].as_str()?;
    let places = u32::try_from(prices["currency_minor_unit"].as_u64()?).ok()?;
    if !money::valid_currency(currency) || places > 4 {
        return None;
    }
    let units = money::parse(prices["price"].as_str()?, 0)?;
    Some((money::format(units, places), currency.to_owned()))
}

fn product(node: &Value) -> Option<Product> {
    let id = node["id"].as_u64()?.to_string();
    let (price, currency) = price(&node["prices"])?;
    let available = node["is_in_stock"] == true && node["is_purchasable"] != false;
    let variations = node["variations"].as_array().cloned().unwrap_or_default();
    // A simple product is its own one variant; a variable one lists its variations, priced
    // "from" the product's price until a payment link is checked.
    let variants = if variations.is_empty() {
        vec![Variant {
            id: id.clone(),
            title: String::new(),
            price,
            available,
        }]
    } else {
        variations
            .iter()
            .take(MAX_VARIANTS)
            .filter_map(|v| {
                let title: Vec<String> = v["attributes"]
                    .as_array()?
                    .iter()
                    .filter_map(|a| a["value"].as_str().map(str::to_owned))
                    .collect();
                Some(Variant {
                    id: v["id"].as_u64()?.to_string(),
                    title: bounded(&title.join(" / ")),
                    price: format!("from {price}"),
                    available,
                })
            })
            .collect()
    };
    Some(Product {
        id,
        title: bounded(node["name"].as_str().unwrap_or("")),
        currency,
        link: node["permalink"].as_str().and_then(crate::page_link),
        variants,
    })
}

pub(crate) async fn products(
    transport: &dyn Transport,
    shop: &Shop,
    words: Option<&str>,
    id: Option<&str>,
    limit: usize,
) -> Result<Vec<Product>, Problem> {
    let request = if let Some(id) = id {
        let mut request = get(shop, &format!("{STORE}/products/{id}"))?;
        request.url.query_pairs_mut().append_pair("_fields", FIELDS);
        request
    } else {
        let mut request = get(shop, &format!("{STORE}/products"))?;
        {
            let mut pairs = request.url.query_pairs_mut();
            pairs.append_pair("per_page", &limit.to_string());
            pairs.append_pair("_fields", FIELDS);
            if let Some(words) = words {
                pairs.append_pair("search", &bounded(words));
            }
        }
        request
    };
    let answer = transport
        .send(request)
        .await
        .map_err(Problem::Unreachable)?;
    if id.is_some() && answer.status == 404 {
        return Ok(Vec::new());
    }
    let nodes = match json_of(&answer)? {
        Value::Array(nodes) => nodes,
        node @ Value::Object(_) => vec![node],
        _ => return Err(Problem::Unexpected),
    };
    Ok(nodes.iter().take(limit).filter_map(product).collect())
}

/// One Store API cart call with the cart's token.
async fn cart(
    transport: &dyn Transport,
    shop: &Shop,
    token: &str,
    path: &str,
    body: Value,
) -> Result<crate::Answer, Problem> {
    let mut headers = HeaderMap::new();
    headers.insert("accept", "application/json".parse().unwrap());
    headers.insert("content-type", "application/json".parse().unwrap());
    headers.insert(
        "cart-token",
        token.parse().map_err(|_| Problem::Unexpected)?,
    );
    let request = Request {
        post: true,
        url: address(shop, &format!("{STORE}/cart/{path}"))?,
        headers,
        body: serde_json::to_vec(&body).map_err(|_| Problem::Unexpected)?,
    };
    transport.send(request).await.map_err(Problem::Unreachable)
}

/// The cart's totals: smallest units of the goods and of the discount, the currency and its
/// places.
fn totals(cart: &Value) -> Result<(u64, u64, String, u32), Problem> {
    let totals = &cart["totals"];
    let currency = totals["currency_code"].as_str().unwrap_or("");
    let places = totals["currency_minor_unit"]
        .as_u64()
        .and_then(|p| u32::try_from(p).ok())
        .filter(|p| *p <= 4)
        .ok_or(Problem::Unexpected)?;
    if !money::valid_currency(currency) {
        return Err(Problem::Unexpected);
    }
    let items =
        money::parse(totals["total_items"].as_str().unwrap_or(""), 0).ok_or(Problem::Unexpected)?;
    let discount = money::parse(totals["total_discount"].as_str().unwrap_or("0"), 0)
        .ok_or(Problem::Unexpected)?;
    Ok((items, discount, currency.to_owned(), places))
}

pub(crate) async fn checkout(
    transport: &dyn Transport,
    shop: &Shop,
    lines: &[Line],
    code: Option<&str>,
) -> Result<Quote, Problem> {
    let answer = transport
        .send(get(shop, &format!("{STORE}/cart"))?)
        .await
        .map_err(Problem::Unreachable)?;
    json_of(&answer)?;
    let token = answer
        .headers
        .get("cart-token")
        .and_then(|value| value.to_str().ok())
        .filter(|token| !token.is_empty() && token.len() <= 2048)
        .ok_or(Problem::Unexpected)?
        .to_owned();
    let mut last = Value::Null;
    for line in lines {
        let id: u64 = line.variant_id.parse().map_err(|_| Problem::Unexpected)?;
        let added = cart(
            transport,
            shop,
            &token,
            "add-item",
            json!({"id": id, "quantity": line.quantity}),
        )
        .await?;
        match added.status {
            400 | 404 | 409 => {
                return Err(Problem::Invalid(
                    "An item is not in this shop, sold out or not available in that quantity; look it up with shop_products.",
                ))
            }
            401 | 403 => return Err(Problem::Refused),
            429 => return Err(Problem::Busy(crate::BUSY)),
            _ => {}
        }
        last = json_of(&added)?;
    }
    let (mut code_in_link, mut code_unchecked) = (false, false);
    if let Some(code) = code {
        let applied = cart(
            transport,
            shop,
            &token,
            "apply-coupon",
            json!({"code": code}),
        )
        .await?;
        match applied.status {
            200..=299 => {
                last = json_of(&applied)?;
                code_in_link = true;
            }
            // The shop does not take the code for this cart.
            400 | 404 | 409 => {}
            401 | 403 => return Err(Problem::Refused),
            // Busy: the sale goes on without the code, and says it was not checked.
            429 => code_unchecked = true,
            _ => return Err(Problem::Unexpected),
        }
    }
    let (subtotal, discount, currency, places) = totals(&last)?;
    let products: Vec<String> = lines
        .iter()
        .map(|line| format!("{}:{}", line.variant_id, line.quantity))
        .collect();
    let mut link = address(shop, "/checkout-link/")?;
    link.query_pairs_mut()
        .append_pair("products", &products.join(","));
    if let (true, Some(code)) = (code_in_link, code) {
        link.query_pairs_mut().append_pair("coupon", code);
    }
    Ok(Quote {
        payment_link: link.to_string(),
        subtotal: money::format(subtotal, places),
        currency,
        code_in_link,
        code_unchecked,
        discount: code_in_link.then(|| money::format(discount, places)),
    })
}

/// A WooCommerce shop whose REST API cannot be reached at its usual address.
const NO_REST: &str = "The shop's WooCommerce REST API did not answer at /wp-json/wc/v3: the owner checks that WordPress uses pretty permalinks (Settings, Permalinks: not \"Plain\") and that the REST API is on.";

/// The order fields read (WordPress REST `_fields`): the address's email only, never the
/// postal address or phone. Line items are asked for whole: WordPress filters nested fields only
/// inside keyed objects, so `line_items.name` would leave the list empty. Only each item's name
/// and quantity are read; WooCommerce itself puts no address or phone in a line item (a plugin's
/// meta_data may hold customer text, which is never read).
const ORDER_FIELDS: &str = "id,number,status,currency,total,billing.email,line_items,refunds";

/// Order `number` (digits) through the REST API with the owner's read-only key, or `None`.
pub(crate) async fn order(
    transport: &dyn Transport,
    shop: &Shop,
    number: &str,
) -> Result<Option<crate::orders::Raw>, Problem> {
    use crate::orders::{word, Item, Raw};
    use base64::Engine as _;
    if shop.client_id.is_empty() || shop.client_secret.is_empty() {
        return Err(Problem::Permission(
            "Order look-ups need a read-only WooCommerce REST API key; the owner adds one on the Shop settings.",
        ));
    }
    // WooCommerce finds an order by its id; a number with letters is no WooCommerce id.
    let number = number.trim_start_matches('#');
    if !crate::valid_id(number) {
        return Ok(None);
    }
    let mut request = get(shop, &format!("/wp-json/wc/v3/orders/{number}"))?;
    request
        .url
        .query_pairs_mut()
        .append_pair("_fields", ORDER_FIELDS);
    let key = base64::engine::general_purpose::STANDARD
        .encode(format!("{}:{}", shop.client_id, shop.client_secret));
    request.headers.insert(
        "authorization",
        format!("Basic {key}")
            .parse()
            .map_err(|_| Problem::Unexpected)?,
    );
    let answer = transport
        .send(request)
        .await
        .map_err(Problem::Unreachable)?;
    if matches!(answer.status, 400 | 404) {
        // Only WooCommerce's own "no such order" means no order; a missing route (plain
        // permalinks, REST API off) is the shop's problem, not the customer's.
        let code = serde_json::from_slice::<Value>(&answer.body)
            .ok()
            .and_then(|body| body["code"].as_str().map(str::to_owned));
        return match code.as_deref() {
            Some("woocommerce_rest_shop_order_invalid_id") => Ok(None),
            _ => Err(Problem::Permission(NO_REST)),
        };
    }
    let node = json_of(&answer)?;
    let status = node["status"].as_str().unwrap_or("");
    let refunded = node["refunds"].as_array().is_some_and(|r| !r.is_empty());
    let refund = match (status, refunded) {
        ("refunded", _) => "refunded",
        (_, true) => "partly refunded",
        _ => "none",
    };
    let paid = match status {
        "processing" | "completed" | "refunded" => "paid",
        "pending" | "failed" => "not paid",
        "on-hold" => "waiting for payment",
        _ => "unknown",
    };
    let delivery = match status {
        "completed" => "completed",
        "processing" => "being prepared",
        _ => "unknown",
    };
    let number_shown = node["number"]
        .as_str()
        .map(str::to_owned)
        .or_else(|| node["id"].as_u64().map(|id| id.to_string()))
        .unwrap_or_default();
    let items = node["line_items"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|item| {
            Some(Item {
                name: bounded(item["name"].as_str()?),
                quantity: item["quantity"].as_u64()?,
            })
        })
        .collect();
    Ok(Some(Raw {
        number: bounded(&number_shown),
        email: node["billing"]["email"]
            .as_str()
            .unwrap_or("")
            .trim()
            .to_lowercase(),
        state: word(status),
        paid: paid.into(),
        refund: refund.into(),
        delivery: delivery.into(),
        items,
        // WooCommerce itself keeps no tracking numbers.
        tracking: Vec::new(),
        money: woo_money(&node),
    }))
}

/// The order's total and the sum of its refunds (WooCommerce writes each refund as a negative
/// total, such as "-5.00").
fn woo_money(node: &Value) -> Option<crate::orders::Money> {
    let currency = node["currency"].as_str()?;
    let places = crate::money::places(currency);
    let mut refunded: u64 = 0;
    for refund in node["refunds"].as_array()? {
        let text = refund["total"].as_str()?.trim();
        let units = crate::money::parse(text.strip_prefix('-').unwrap_or(text), places)?;
        refunded = refunded.checked_add(units)?;
    }
    crate::orders::Money::read(
        currency,
        node["total"].as_str()?,
        &crate::money::format(refunded, places),
    )
}
