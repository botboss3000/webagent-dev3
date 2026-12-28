//! A pretend shop, Shopify or WooCommerce, answering in each one's own shapes. It records
//! every request so tests can see where requests went and what they carried.
use crate::{Answer, Failure, HeaderMap, Kind, Pending, Request, Transport};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::sync::Mutex;

pub(crate) const HOST: &str = "pretend.example";

pub(crate) struct Item {
    pub id: u64,
    pub title: String,
    /// Smallest units.
    pub price: u64,
    pub in_stock: bool,
    /// Shopify's product status: ACTIVE, DRAFT or ARCHIVED.
    pub status: &'static str,
    /// Published on the online store.
    pub published: bool,
}

impl Item {
    fn new(id: u64, title: &str, price: u64, in_stock: bool) -> Self {
        Self {
            id,
            title: title.into(),
            price,
            in_stock,
            status: "ACTIVE",
            published: true,
        }
    }

    /// What a WooCommerce shop's public Store API shows: published products only.
    fn public(&self) -> bool {
        self.status == "ACTIVE" && self.published
    }
}

pub(crate) struct Pretend {
    pub kind: Kind,
    pub items: Vec<Item>,
    /// Active codes and their discount in smallest units per cart.
    pub codes: Vec<(String, u64)>,
    /// The client secret Shopify accepts.
    pub secret: String,
    pub seen: Mutex<Vec<Request>>,
    /// The Shopify app lacks the read discounts permission.
    pub deny_discounts: bool,
    /// Cart calls answer 429: `Some("add-item")` or `Some("apply-coupon")`.
    pub busy: Option<&'static str>,
    /// Cart calls answer with this status instead (401, 403, 404, 409 ...).
    pub cart_status: Option<u16>,
    /// The Shopify app lacks the read orders permission.
    pub deny_orders: bool,
    /// The Shopify app may not read customers' email (protected customer data).
    pub unapproved_email: bool,
    /// The WooCommerce REST API route is missing (plain permalinks).
    pub no_rest: bool,
    carts: Mutex<HashMap<String, Vec<(u64, u32, Option<u64>)>>>,
}

/// The pretend shop's orders: number, email and Shopify financial status.
pub const ORDERS: &[(&str, &str, &str, &str)] = &[
    // Shopify name, WooCommerce id, email, Shopify financial status.
    ("#1001", "1001", "ann@example.com", "PAID"),
    ("#10011", "10011", "bob@example.com", "PARTIALLY_REFUNDED"),
    ("ACME2002-EU", "", "cat@example.com", "PAID"),
    // The shop gave no email for this order.
    ("#3003", "3003", "", "PAID"),
    ("#4004", "4004", "ann@example.com", "REFUNDED"),
    ("#5005", "5005", "ann@example.com", "PENDING"),
];

/// Every pretend order costs 25.00 EUR; refunded so far by its status.
fn refunded(status: &str) -> &'static str {
    match status {
        "REFUNDED" => "25.00",
        "PARTIALLY_REFUNDED" => "5.00",
        _ => "0.0",
    }
}

impl Pretend {
    pub(crate) fn new(kind: Kind) -> Self {
        Self {
            kind,
            items: vec![
                Item::new(11, "Blue mug", 1250, true),
                Item::new(12, "Red mug", 900, true),
                Item::new(13, "Gold mug", 9900, false),
                Item {
                    status: "DRAFT",
                    ..Item::new(21, "Draft mug", 100, true)
                },
                Item {
                    status: "ARCHIVED",
                    ..Item::new(22, "Archived mug", 100, true)
                },
                Item {
                    published: false,
                    ..Item::new(23, "Hidden mug", 100, true)
                },
            ],
            deny_discounts: false,
            busy: None,
            cart_status: None,
            deny_orders: false,
            unapproved_email: false,
            no_rest: false,
            codes: vec![("SAVE5".into(), 500)],
            secret: "right".into(),
            seen: Mutex::new(Vec::new()),
            carts: Mutex::new(HashMap::new()),
        }
    }

    fn item(&self, id: u64) -> Option<&Item> {
        self.items.iter().find(|item| item.id == id)
    }

    fn answer(status: u16, body: &Value) -> Answer {
        Answer {
            status,
            body: body.to_string().into_bytes(),
            headers: HeaderMap::new(),
        }
    }

    fn shopify(&self, request: &Request) -> Answer {
        let path = request.url.path();
        if path == "/admin/oauth/access_token" {
            let form: HashMap<String, String> = url::form_urlencoded::parse(&request.body)
                .into_owned()
                .collect();
            if form.get("client_secret") != Some(&self.secret) {
                return Self::answer(401, &json!({"error":"invalid_client"}));
            }
            return Self::answer(200, &json!({"access_token":"token-1","expires_in":86399}));
        }
        if path != format!("/admin/api/{}/graphql.json", crate::shopify::API_VERSION) {
            return Self::answer(404, &json!({}));
        }
        if request
            .headers
            .get("x-shopify-access-token")
            .and_then(|v| v.to_str().ok())
            != Some("token-1")
        {
            return Self::answer(401, &json!({"errors":"bad token"}));
        }
        let body: Value = serde_json::from_slice(&request.body).unwrap();
        let (query, vars) = (body["query"].as_str().unwrap(), &body["variables"]);
        let url = |item: &Item| {
            item.published
                .then(|| format!("https://{HOST}/products/{}", item.id))
        };
        let product = |item: &Item| {
            json!({
                "id": format!("gid://shopify/Product/{}", item.id),
                "title": item.title,
                "status": item.status,
                "onlineStoreUrl": url(item),
                "variants": {"nodes": [{
                    "id": format!("gid://shopify/ProductVariant/{}", item.id),
                    "title": "Default Title",
                    "price": crate::money::format(item.price, 2),
                    "availableForSale": item.in_stock,
                }]},
            })
        };
        let mut data = json!({"shop": {"currencyCode": "EUR"}});
        if query.contains("orders(") {
            if self.deny_orders {
                return Self::answer(
                    200,
                    &json!({"errors": [{"message": "Access denied",
                    "extensions": {"code": "ACCESS_DENIED"}}]}),
                );
            }
            // Shopify's search finds by name, also near misses; our code picks the exact one.
            let q = vars["q"].as_str().unwrap();
            let term = crate::orders::plain_number(q.trim_start_matches("name:"));
            let nodes: Vec<Value> = ORDERS
                .iter()
                .filter(|order| crate::orders::plain_number(order.0).contains(&term))
                .map(|(name, _, email, refund)| json!({
                    "name": name,
                    "email": if self.unapproved_email || email.is_empty() { Value::Null } else { json!(email) },
                    "cancelledAt": null, "closed": false,
                    "displayFinancialStatus": refund, "displayFulfillmentStatus": "FULFILLED",
                    // The shop keeps its books in USD; the customer paid in EUR.
                    "totalPriceSet": {"shopMoney": {"amount": "27.0", "currencyCode": "USD"},
                        "presentmentMoney": {"amount": "25.0", "currencyCode": "EUR"}},
                    "totalRefundedSet": {"shopMoney": {"amount": "1.0", "currencyCode": "USD"},
                        "presentmentMoney": {"amount": refunded(refund), "currencyCode": "EUR"}},
                    "shippingAddress": {"address1": "1 Secret Street"}, "phone": "+15550100",
                    "lineItems": {"nodes": [{"name": "Blue mug", "quantity": 2}]},
                    "fulfillments": [{"trackingInfo": [{"company": "Post", "number": "TRACK1",
                        "url": "https://track.example.com/TRACK1"}]}],
                }))
                .collect();
            if self.unapproved_email {
                return Self::answer(
                    200,
                    &json!({"data": {"orders": {"nodes": nodes}},
                    "errors": [{"message": "This app is not approved to use the email field."}]}),
                );
            }
            data["orders"] = json!({"nodes": nodes});
        } else if query.contains("codeDiscountNodeByCode") {
            if self.deny_discounts {
                return Self::answer(
                    200,
                    &json!({"data": null,
                    "errors": [{"message": "Access denied", "extensions": {"code": "ACCESS_DENIED"}}]}),
                );
            }
            let known = self
                .codes
                .iter()
                .any(|(code, _)| code == vars["code"].as_str().unwrap());
            data["codeDiscountNodeByCode"] = if known {
                json!({"codeDiscount": {"status": "ACTIVE"}})
            } else {
                Value::Null
            };
        } else if query.contains("product(id") {
            let id = vars["id"]
                .as_str()
                .unwrap()
                .rsplit('/')
                .next()
                .unwrap()
                .parse()
                .unwrap();
            data["product"] = self.item(id).map_or(Value::Null, product);
        } else if query.contains("products(") {
            // Shopify's status filters, then quoted words, each of which must be in the title.
            let q = vars["q"].as_str().unwrap_or("").to_lowercase();
            let active = q.contains("status:active");
            let published = q.contains("published_status:published");
            let words = q
                .replace("published_status:published", " ")
                .replace("status:active", " ")
                .replace('"', " ");
            let n = vars["n"].as_u64().unwrap() as usize;
            let nodes: Vec<Value> = self
                .items
                .iter()
                .filter(|item| !active || item.status == "ACTIVE")
                .filter(|item| !published || item.published)
                .filter(|item| {
                    words
                        .split_whitespace()
                        .all(|w| item.title.to_lowercase().contains(w))
                })
                .take(n)
                .map(product)
                .collect();
            data["products"] = json!({"nodes": nodes});
        } else {
            let nodes: Vec<Value> = vars["ids"]
                .as_array()
                .unwrap()
                .iter()
                .map(|id| {
                    let id = id
                        .as_str()
                        .unwrap()
                        .rsplit('/')
                        .next()
                        .unwrap()
                        .parse()
                        .unwrap();
                    self.item(id).map_or(Value::Null, |item| {
                        json!({
                            "id": format!("gid://shopify/ProductVariant/{}", item.id),
                            "price": crate::money::format(item.price, 2),
                            "availableForSale": item.in_stock,
                            "product": {"status": item.status, "onlineStoreUrl": url(item)},
                        })
                    })
                })
                .collect();
            data["nodes"] = json!(nodes);
        }
        Self::answer(200, &json!({"data": data}))
    }

    fn woo_product(item: &Item) -> Value {
        json!({
            "id": item.id, "name": item.title,
            "permalink": format!("https://{HOST}/product/{}", item.id),
            "prices": {"price": item.price.to_string(), "currency_code": "EUR", "currency_minor_unit": 2},
            "is_in_stock": item.in_stock, "is_purchasable": true, "variations": [],
        })
    }

    fn woo_cart(&self, token: &str) -> Value {
        let carts = self.carts.lock().unwrap();
        let lines = carts.get(token).cloned().unwrap_or_default();
        let items: u64 = lines
            .iter()
            .map(|(id, n, _)| self.item(*id).unwrap().price * u64::from(*n))
            .sum();
        let discount: u64 = lines.iter().filter_map(|(_, _, d)| *d).sum();
        json!({"totals": {"total_items": items.to_string(), "total_discount": discount.to_string(),
               "currency_code": "EUR", "currency_minor_unit": 2}})
    }

    fn woo_order(&self, request: &Request, number: &str) -> Answer {
        use base64::Engine as _;
        let key = base64::engine::general_purpose::STANDARD.encode(format!("id:{}", self.secret));
        let sent = request
            .headers
            .get("authorization")
            .and_then(|v| v.to_str().ok());
        if sent != Some(format!("Basic {key}").as_str()) {
            return Self::answer(401, &json!({"code": "woocommerce_rest_cannot_view"}));
        }
        if self.no_rest {
            return Self::answer(404, &json!({"code": "rest_no_route"}));
        }
        match ORDERS
            .iter()
            .find(|order| !order.1.is_empty() && order.1 == number)
        {
            // The record holds the postal address and phone too; `_fields` must leave them out.
            Some((_, number, email, refund)) => Self::answer(
                200,
                &wp_fields(
                    request,
                    json!({
                        "id": number.parse::<u64>().unwrap(), "number": number,
                        "status": match *refund { "PARTIALLY_REFUNDED" => "completed", "REFUNDED" => "refunded", "PENDING" => "pending", _ => "processing" },
                        "currency": "EUR", "total": "25.00",
                        "billing": {"email": email, "address_1": "1 Secret Street", "phone": "+15550100"},
                        "line_items": [{"name": "Blue mug", "quantity": 2}],
                        "refunds": match *refund { "PARTIALLY_REFUNDED" => json!([{"total": "-5.00"}]), "REFUNDED" => json!([{"total": "-25.00"}]), _ => json!([]) },
                    }),
                ),
            ),
            None => Self::answer(
                404,
                &json!({"code": "woocommerce_rest_shop_order_invalid_id"}),
            ),
        }
    }

    fn woo(&self, request: &Request) -> Answer {
        if let Some(number) = request.url.path().strip_prefix("/wp-json/wc/v3/orders/") {
            return self.woo_order(request, number);
        }
        let path = request
            .url
            .path()
            .strip_prefix("/wp-json/wc/store/v1")
            .unwrap_or("");
        let token = request
            .headers
            .get("cart-token")
            .and_then(|v| v.to_str().ok())
            .unwrap_or("")
            .to_owned();
        if let (true, Some(cart_call)) = (request.post, path.strip_prefix("/cart/")) {
            if self.busy == Some(cart_call) {
                return Self::answer(429, &json!({"code": "too_many_requests"}));
            }
            if let Some(status) = self.cart_status {
                return Self::answer(status, &json!({"code": "pretend"}));
            }
        }
        match (request.post, path) {
            (false, "/products") => {
                let pairs: HashMap<String, String> =
                    request.url.query_pairs().into_owned().collect();
                let words = pairs
                    .get("search")
                    .cloned()
                    .unwrap_or_default()
                    .to_lowercase();
                let n: usize = pairs["per_page"].parse().unwrap();
                let list: Vec<Value> = self
                    .items
                    .iter()
                    .filter(|item| item.public() && item.title.to_lowercase().contains(&words))
                    .take(n)
                    .map(Self::woo_product)
                    .collect();
                Self::answer(200, &json!(list))
            }
            (false, "/cart") => {
                let token = format!("cart-{}", self.carts.lock().unwrap().len() + 1);
                self.carts.lock().unwrap().insert(token.clone(), Vec::new());
                let mut answer = Self::answer(200, &self.woo_cart(&token));
                answer.headers.insert("cart-token", token.parse().unwrap());
                answer
            }
            (true, "/cart/add-item") => {
                let body: Value = serde_json::from_slice(&request.body).unwrap();
                let id = body["id"].as_u64().unwrap();
                match self.item(id) {
                    Some(item)
                        if item.public()
                            && item.in_stock
                            && self.carts.lock().unwrap().contains_key(&token) =>
                    {
                        let n = u32::try_from(body["quantity"].as_u64().unwrap()).unwrap();
                        self.carts
                            .lock()
                            .unwrap()
                            .get_mut(&token)
                            .unwrap()
                            .push((id, n, None));
                        Self::answer(201, &self.woo_cart(&token))
                    }
                    _ => Self::answer(
                        400,
                        &json!({"code":"woocommerce_rest_cart_invalid_product"}),
                    ),
                }
            }
            (true, "/cart/apply-coupon") => {
                let body: Value = serde_json::from_slice(&request.body).unwrap();
                let found = self
                    .codes
                    .iter()
                    .find(|(code, _)| code == body["code"].as_str().unwrap());
                match found {
                    Some((_, off)) => {
                        self.carts.lock().unwrap().get_mut(&token).unwrap().push((
                            11,
                            0,
                            Some(*off),
                        ));
                        Self::answer(200, &self.woo_cart(&token))
                    }
                    None => {
                        Self::answer(400, &json!({"code":"woocommerce_rest_cart_coupon_error"}))
                    }
                }
            }
            (false, other) => match other
                .strip_prefix("/products/")
                .and_then(|id| id.parse().ok())
            {
                Some(id) => match self.item(id).filter(|item| item.public()) {
                    Some(item) => Self::answer(200, &Self::woo_product(item)),
                    None => {
                        Self::answer(404, &json!({"code":"woocommerce_rest_product_invalid_id"}))
                    }
                },
                None => Self::answer(404, &json!({})),
            },
            _ => Self::answer(404, &json!({})),
        }
    }
}

impl Transport for Pretend {
    fn send(&self, request: Request) -> Pending<'_, Result<Answer, Failure>> {
        self.seen.lock().unwrap().push(request.clone());
        let answer = if request.url.host_str() != Some(HOST) || request.url.scheme() != "https" {
            Err(Failure::Address)
        } else if self.kind == Kind::Shopify {
            Ok(self.shopify(&request))
        } else {
            Ok(self.woo(&request))
        };
        Box::pin(async move { answer })
    }
}

/// WordPress's `_fields` as `rest_filter_response_fields` applies it to one object: each listed
/// path keeps that key, and a nested path (`billing.email`) keeps only the named keys of a keyed
/// object. Inside a list the item keys are 0, 1, …, so `line_items.name` leaves the list empty:
/// a nested field of a list must not be asked for.
fn wp_fields(request: &Request, value: Value) -> Value {
    fn keep(value: Value, tree: &serde_json::Map<String, Value>) -> Value {
        if tree.is_empty() {
            return value;
        }
        match value {
            Value::Object(object) => Value::Object(
                object
                    .into_iter()
                    .filter_map(|(key, inner)| {
                        let below = tree.get(&key)?.as_object()?;
                        Some((key, keep(inner, below)))
                    })
                    .collect(),
            ),
            Value::Array(items) => Value::Array(
                items
                    .into_iter()
                    .enumerate()
                    .filter_map(|(index, inner)| {
                        let below = tree.get(&index.to_string())?.as_object()?;
                        Some(keep(inner, below))
                    })
                    .collect(),
            ),
            other => other,
        }
    }
    let Some((_, fields)) = request
        .url
        .query_pairs()
        .find(|(name, _)| name == "_fields")
    else {
        return value;
    };
    let mut tree = serde_json::Map::new();
    for path in fields.split(',').filter(|path| !path.is_empty()) {
        let mut node = &mut tree;
        for part in path.split('.') {
            node = node
                .entry(part)
                .or_insert_with(|| Value::Object(serde_json::Map::new()))
                .as_object_mut()
                .expect("an object");
        }
    }
    keep(value, &tree)
}
