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
