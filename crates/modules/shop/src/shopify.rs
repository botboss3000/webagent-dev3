//! Shopify: the owner's own Dev Dashboard app. Its client id and secret are exchanged for an
//! access token that lasts about a day (client credentials grant); products, prices and codes
//! are read with the Admin GraphQL API; the payment link is the shop's cart link.
//!
//! The Admin API also returns draft, archived and unpublished products. Only products that are
//! active and published on the online store (`onlineStoreUrl` set) are ever shown or sold;
//! the filter is applied here, after the answer, never in the search text.
use crate::{
    address, bounded, json_of, money, HeaderMap, Line, Problem, Product, Quote, Request, Shop,
    Transport, Variant, MAX_VARIANTS,
};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};

/// The Admin API version asked for.
pub const API_VERSION: &str = "2026-10";
/// A token is renewed this long before Shopify says it ends.
const EARLY: Duration = Duration::from_secs(600);
const PRODUCTS_DENIED: &str = "The shop's app lacks the \"read products\" permission; the owner adds it in Shopify's Dev Dashboard and installs the app again.";
const ORDERS_DENIED: &str = "The shop's app lacks the \"read orders\" permission; the owner adds it in Shopify's Dev Dashboard and installs the app again.";
const EMAIL_DENIED: &str = "The shop's app may not read customers' email addresses, which order look-ups compare: the owner requests \"Protected customer data access\" with the email field in Shopify's Dev Dashboard (the app's Settings, Access requests).";
const DISCOUNTS_DENIED: &str = "The shop's app lacks the \"read discounts\" permission; the owner adds it in Shopify's Dev Dashboard and installs the app again.";

/// Tokens by secret reference, each with when it must be renewed. Only this process sees them.
static TOKENS: Mutex<Option<HashMap<String, (String, Instant)>>> = Mutex::new(None);

fn kept(key: &str) -> Option<String> {
    let tokens = TOKENS.lock().ok()?;
    let (token, until) = tokens.as_ref()?.get(key)?;
    (Instant::now() < *until).then(|| token.clone())
}

fn keep(key: &str, token: &str, life: Duration) {
    if let Ok(mut tokens) = TOKENS.lock() {
        let until = Instant::now() + life.saturating_sub(EARLY);
        tokens
            .get_or_insert_with(HashMap::new)
            .insert(key.to_owned(), (token.to_owned(), until));
    }
}

/// Forget the token of `key`, as after the shop refused it.
pub fn forget(key: &str) {
    if let Ok(mut tokens) = TOKENS.lock() {
        if let Some(tokens) = tokens.as_mut() {
            tokens.remove(key);
        }
    }
}

async fn token(transport: &dyn Transport, shop: &Shop) -> Result<String, Problem> {
    if let Some(token) = kept(&shop.token_key) {
        return Ok(token);
    }
    let body = url::form_urlencoded::Serializer::new(String::new())
        .append_pair("grant_type", "client_credentials")
        .append_pair("client_id", &shop.client_id)
        .append_pair("client_secret", &shop.client_secret)
        .finish();
    let mut headers = HeaderMap::new();
    headers.insert(
        "content-type",
        "application/x-www-form-urlencoded".parse().unwrap(),
    );
    headers.insert("accept", "application/json".parse().unwrap());
    let request = Request {
        post: true,
        url: address(shop, "/admin/oauth/access_token")?,
        headers,
        body: body.into_bytes(),
    };
    let answer = transport
        .send(request)
        .await
        .map_err(Problem::Unreachable)?;
    if (400..500).contains(&answer.status) {
        return Err(Problem::Refused);
    }
    let value = json_of(&answer)?;
    let token = value["access_token"].as_str().ok_or(Problem::Unexpected)?;
    let life = value["expires_in"].as_u64().unwrap_or(3600);
    keep(&shop.token_key, token, Duration::from_secs(life));
    Ok(token.to_owned())
}

/// One Admin GraphQL query; a refused token is forgotten so the next call gets a new one. A
/// missing permission (Shopify answers 200 with ACCESS_DENIED) is `Problem::Permission(denied)`.
async fn graphql(
    transport: &dyn Transport,
    shop: &Shop,
    query: &str,
    variables: Value,
    denied: &'static str,
) -> Result<Value, Problem> {
    let token = token(transport, shop).await?;
    let mut headers = HeaderMap::new();
    headers.insert("content-type", "application/json".parse().unwrap());
    headers.insert(
        "x-shopify-access-token",
        token.parse().map_err(|_| Problem::Unexpected)?,
    );
    let request = Request {
        post: true,
        url: address(shop, &format!("/admin/api/{API_VERSION}/graphql.json"))?,
        headers,
        body: serde_json::to_vec(&json!({"query":query,"variables":variables}))
            .map_err(|_| Problem::Unexpected)?,
    };
    let answer = transport
        .send(request)
        .await
        .map_err(Problem::Unreachable)?;
    let value = json_of(&answer).inspect_err(|problem| {
        if *problem == Problem::Refused {
            forget(&shop.token_key);
        }
    })?;
    if let Some(errors) = value.get("errors").filter(|e| !e.is_null()) {
        let denied_here = errors.as_array().is_some_and(|errors| {
            errors
                .iter()
                .any(|e| e["extensions"]["code"] == "ACCESS_DENIED")
        });
        // Protected customer data the app was not approved for: HTTP 200, an error such as
        // "This app is not approved to use the email field", and the field null.
        let unapproved = errors.as_array().is_some_and(|errors| {
            errors.iter().any(|e| {
                e["message"]
                    .as_str()
                    .is_some_and(|m| m.contains("not approved"))
            })
        });
        return Err(if denied_here {
            Problem::Permission(denied)
        } else if unapproved && denied == ORDERS_DENIED {
            Problem::Permission(EMAIL_DENIED)
        } else {
            Problem::Unexpected
        });
    }
    if !value["data"].is_object() {
        return Err(Problem::Unexpected);
    }
    Ok(value["data"].clone())
}

/// Shopify search terms for products that are active and published (before the customer's
/// quoted words).
const ON_SALE: &str = "status:active published_status:published";
const PRODUCT_FIELDS: &str = "id title status onlineStoreUrl variants(first: 20) { nodes { id title price availableForSale } }";

/// The number at the end of a Shopify id (`gid://shopify/Product/123` is 123).
fn number(gid: &Value) -> Option<String> {
    let id = gid.as_str()?.rsplit('/').next()?;
    crate::valid_id(id).then(|| id.to_owned())
}

/// Whether a product node is for sale to anyone: active and published on the online store.
fn on_sale(product: &Value) -> bool {
    product["status"] == "ACTIVE"
        && product["onlineStoreUrl"]
            .as_str()
            .is_some_and(|url| !url.is_empty())
}

/// The customer's words as plain quoted words for Shopify's search syntax: letters, digits and
/// spaces only, so no field, operator or wildcard of theirs reaches the query.
pub(crate) fn search_words(words: &str) -> Option<String> {
    let plain: String = words
        .chars()
        .map(|c| if c.is_alphanumeric() { c } else { ' ' })
        .collect();
    let quoted: Vec<String> = plain
        .split_whitespace()
        .take(10)
        .map(|word| format!("\"{}\"", bounded(word)))
        .collect();
    (!quoted.is_empty()).then(|| quoted.join(" "))
}

fn product(node: &Value, currency: &str) -> Option<Product> {
    if !on_sale(node) {
        return None;
    }
    let variants = node["variants"]["nodes"]
        .as_array()?
        .iter()
        .take(MAX_VARIANTS)
        .filter_map(|v| {
            Some(Variant {
                id: number(&v["id"])?,
                title: bounded(v["title"].as_str().unwrap_or("")),
                price: bounded(v["price"].as_str()?),
                available: v["availableForSale"] == true,
            })
        })
        .collect();
    Some(Product {
        id: number(&node["id"])?,
        title: bounded(node["title"].as_str().unwrap_or("")),
        currency: currency.to_owned(),
        link: node["onlineStoreUrl"].as_str().and_then(crate::page_link),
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
    let data = if let Some(id) = id {
        let query = format!(
            "query($id: ID!) {{ shop {{ currencyCode }} product(id: $id) {{ {PRODUCT_FIELDS} }} }}"
        );
        let id = format!("gid://shopify/Product/{id}");
        graphql(transport, shop, &query, json!({"id": id}), PRODUCTS_DENIED).await?
    } else {
        let query = format!(
            "query($q: String, $n: Int!) {{ shop {{ currencyCode }} products(first: $n, query: $q) {{ nodes {{ {PRODUCT_FIELDS} }} }} }}"
        );
        // Our own filter first, so drafts and unpublished products do not use up `limit`; the
        // check after the answer (`on_sale`) is still the rule that counts.
        let q = match words.and_then(search_words) {
            Some(words) => format!("{ON_SALE} {words}"),
            None => ON_SALE.to_owned(),
        };
        let variables = json!({"q": q, "n": limit});
        graphql(transport, shop, &query, variables, PRODUCTS_DENIED).await?
    };
    let currency = data["shop"]["currencyCode"].as_str().unwrap_or("");
    if !money::valid_currency(currency) {
        return Err(Problem::Unexpected);
    }
    let nodes: Vec<Value> = if id.is_some() {
        data["product"]
            .as_object()
            .map(|_| data["product"].clone())
            .into_iter()
            .collect()
    } else {
        data["products"]["nodes"]
            .as_array()
            .cloned()
            .unwrap_or_default()
    };
    Ok(nodes
        .iter()
        .filter_map(|node| product(node, currency))
        .take(limit)
        .collect())
}

/// Whether discount code `code` is active in the shop. Active does not mean it applies to a
/// given cart: the payment page decides that.
async fn code_active(transport: &dyn Transport, shop: &Shop, code: &str) -> Result<bool, Problem> {
    let query = "query($code: String!) { codeDiscountNodeByCode(code: $code) { codeDiscount { \
        ... on DiscountCodeBasic { status } ... on DiscountCodeBxgy { status } \
        ... on DiscountCodeFreeShipping { status } } } }";
    let data = graphql(
        transport,
        shop,
        query,
        json!({"code": code}),
        DISCOUNTS_DENIED,
    )
    .await?;
    Ok(data["codeDiscountNodeByCode"]["codeDiscount"]["status"] == "ACTIVE")
}

/// The page's "Test connection": products and discounts can both be read.
pub(crate) async fn test(transport: &dyn Transport, shop: &Shop) -> Result<(), Problem> {
    products(transport, shop, None, None, 1).await?;
    code_active(transport, shop, "WEBAGENT-CONNECTION-TEST").await?;
    Ok(())
}

pub(crate) async fn checkout(
    transport: &dyn Transport,
    shop: &Shop,
    lines: &[Line],
    code: Option<&str>,
) -> Result<Quote, Problem> {
    let ids: Vec<String> = lines
        .iter()
        .map(|line| format!("gid://shopify/ProductVariant/{}", line.variant_id))
        .collect();
    let query = "query($ids: [ID!]!) { shop { currencyCode } nodes(ids: $ids) { \
        ... on ProductVariant { id price availableForSale product { status onlineStoreUrl } } } }";
    let data = graphql(transport, shop, query, json!({"ids": ids}), PRODUCTS_DENIED).await?;
    let currency = data["shop"]["currencyCode"].as_str().unwrap_or("");
    if !money::valid_currency(currency) {
        return Err(Problem::Unexpected);
    }
    let places = money::places(currency);
    let nodes = data["nodes"].as_array().ok_or(Problem::Unexpected)?;
    if nodes.len() != lines.len() {
        return Err(Problem::Unexpected);
    }
    let mut subtotal: u64 = 0;
    for (line, node) in lines.iter().zip(nodes) {
        if number(&node["id"]).as_deref() != Some(line.variant_id.as_str())
            || !on_sale(&node["product"])
        {
            return Err(Problem::Invalid(
                "A variant_id is not in this shop; look it up with shop_products.",
            ));
        }
        if node["availableForSale"] != true {
            return Err(Problem::Invalid("An item is sold out."));
        }
        let price = money::parse(node["price"].as_str().unwrap_or(""), places)
            .ok_or(Problem::Unexpected)?;
        subtotal = price
            .checked_mul(u64::from(line.quantity))
            .and_then(|cost| subtotal.checked_add(cost))
            .ok_or(Problem::Unexpected)?;
    }
    // A missing discounts permission leaves the code out; it never stops the sale.
    let (code_in_link, code_unchecked) = match code {
        None => (false, false),
        Some(code) => match code_active(transport, shop, code).await {
            Ok(active) => (active, false),
            Err(Problem::Permission(_)) => (false, true),
            Err(problem) => return Err(problem),
        },
    };
    let items: Vec<String> = lines
        .iter()
        .map(|line| format!("{}:{}", line.variant_id, line.quantity))
        .collect();
    let mut link = address(shop, &format!("/cart/{}", items.join(",")))?;
    if let (true, Some(code)) = (code_in_link, code) {
        link.query_pairs_mut().append_pair("discount", code);
    }
    Ok(Quote {
        payment_link: link.to_string(),
        subtotal: money::format(subtotal, places),
        currency: currency.to_owned(),
        code_in_link,
        code_unchecked,
        discount: None,
    })
}

/// The order fields read: never an address or phone number.
const ORDER_FIELDS: &str = "name email cancelledAt closed displayFinancialStatus \
    totalPriceSet { presentmentMoney { amount currencyCode } } \
    totalRefundedSet { presentmentMoney { amount currencyCode } } \
    displayFulfillmentStatus lineItems(first: 20) { nodes { name quantity } } \
    fulfillments(first: 5) { trackingInfo(first: 3) { company number url } }";

/// Order `number` (digits) as the shop has it, or `None`.
pub(crate) async fn order(
    transport: &dyn Transport,
    shop: &Shop,
    number: &str,
) -> Result<Option<crate::orders::Raw>, Problem> {
    use crate::orders::{word, Item, Raw, Tracking};
    let query = format!(
        "query($q: String!) {{ orders(first: 5, query: $q) {{ nodes {{ {ORDER_FIELDS} }} }} }}"
    );
    // `number` holds only letters, digits, `#` and `-` (orders::number), so the search text has
    // no operator of the customer's. Plain digits are searched as Shopify's default `#<digits>`
    // name; a number with letters is searched as typed.
    let search = if number.bytes().all(|b| b.is_ascii_digit()) {
        format!("name:#{number}")
    } else {
        format!("name:{number}")
    };
    let variables = json!({"q": search});
    let data = graphql(transport, shop, &query, variables, ORDERS_DENIED).await?;
    let Some(nodes) = data["orders"]["nodes"].as_array() else {
        return Err(Problem::Unexpected);
    };
    let Some(node) = nodes
        .iter()
        .find(|node| crate::orders::same_number(node["name"].as_str().unwrap_or(""), number))
    else {
        return Ok(None);
    };
    let financial = node["displayFinancialStatus"].as_str().unwrap_or("");
    let refund = match financial {
        "REFUNDED" => "refunded",
        "PARTIALLY_REFUNDED" => "partly refunded",
        _ => "none",
    };
    let state = if node["cancelledAt"].is_string() {
        "cancelled"
    } else if node["closed"] == true {
        "completed"
    } else {
        "open"
    };
    let items = node["lineItems"]["nodes"]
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
    let tracking = node["fulfillments"]
        .as_array()
        .into_iter()
        .flatten()
        .flat_map(|f| f["trackingInfo"].as_array().cloned().unwrap_or_default())
        .map(|t| Tracking {
            company: bounded(t["company"].as_str().unwrap_or("")),
            number: bounded(t["number"].as_str().unwrap_or("")),
            link: t["url"].as_str().and_then(crate::page_link),
        })
        .collect();
    Ok(Some(Raw {
        number: bounded(node["name"].as_str().unwrap_or("")),
        email: node["email"].as_str().unwrap_or("").trim().to_lowercase(),
        state: state.into(),
        paid: word(financial),
        refund: refund.into(),
        delivery: match node["displayFulfillmentStatus"].as_str() {
            Some(status) => word(status),
            None => "unknown".into(),
        },
        items,
        tracking,
        money: shopify_money(node),
    }))
}

/// The order's total and refunded amounts in the currency the customer paid in (presentment);
/// none when either is missing or the two differ.
fn shopify_money(node: &Value) -> Option<crate::orders::Money> {
    let total = &node["totalPriceSet"]["presentmentMoney"];
    let refunded = &node["totalRefundedSet"]["presentmentMoney"];
    let currency = total["currencyCode"].as_str()?;
    if refunded["currencyCode"].as_str()? != currency {
        return None;
    }
    crate::orders::Money::read(
        currency,
        total["amount"].as_str()?,
        refunded["amount"].as_str()?,
    )
}

#[cfg(test)]
mod money_tests {
    use super::shopify_money;
    use serde_json::json;

    fn node(total: (&str, &str), refunded: (&str, &str)) -> serde_json::Value {
        json!({
            "totalPriceSet": {"shopMoney": {"amount": "99.0", "currencyCode": "USD"},
                "presentmentMoney": {"amount": total.0, "currencyCode": total.1}},
            "totalRefundedSet": {"shopMoney": {"amount": "0.0", "currencyCode": "USD"},
                "presentmentMoney": {"amount": refunded.0, "currencyCode": refunded.1}},
        })
    }

    #[test]
    fn the_amount_is_what_the_customer_paid_in_never_the_shops_own_currency() {
        let money = shopify_money(&node(("25.0", "EUR"), ("5.0", "EUR"))).unwrap();
        assert_eq!(
            (money.currency.as_str(), money.total, money.refunded),
            ("EUR", 2500, 500)
        );
        // Total and refunds in different currencies, or no presentment amounts: not checked.
        assert!(shopify_money(&node(("25.0", "EUR"), ("5.0", "USD"))).is_none());
        assert!(shopify_money(
            &json!({"totalPriceSet": {"shopMoney": {"amount": "25.0", "currencyCode": "USD"}},
            "totalRefundedSet": {"shopMoney": {"amount": "0.0", "currencyCode": "USD"}}})
        )
        .is_none());
    }
}
