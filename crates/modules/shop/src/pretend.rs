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
    carts: Mutex<HashMap<String, Vec<(u64, u32, Option<u64>)>>>,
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
        if query.contains("codeDiscountNodeByCode") {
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

    fn woo(&self, request: &Request) -> Answer {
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
