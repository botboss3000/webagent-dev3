//! The Shop: one agent's own shop (Shopify or WooCommerce) behind one neutral interface.
//!
//! The agent finds products and builds the shop's own payment link; the customer pays on the
//! shop's page, so nothing here moves money. Prices and discounts always come from the shop:
//! the model names items, quantities and at most one code the owner ticked. Text from the shop
//! is outside content, bounded in size and handed to the model as data.
//! Design: docs/shop.md.
pub mod args;
pub mod connection;
pub mod money;
pub mod orders;
pub mod refunds;
pub mod shopify;
pub mod storage;
pub mod woo;

use serde::{Deserialize, Serialize};
use std::future::Future;
use std::pin::Pin;
use std::time::Duration;
pub use webagent_web_egress::{Failure, HeaderMap};

/// Products one search returns at most.
pub const MAX_PRODUCTS: usize = 20;
/// Variants listed per product at most.
pub const MAX_VARIANTS: usize = 20;
/// Lines of one payment link at most, and the largest quantity of one line.
pub const MAX_LINES: usize = 20;
pub const MAX_QUANTITY: u32 = 99;
/// Characters of one text field from the shop that the model sees at most.
pub const MAX_TEXT: usize = 200;
/// Bytes of one answer from the shop read at most.
pub const MAX_ANSWER: usize = 512 * 1024;
/// Time for one request to the shop, look-up and connection included.
pub const LIMIT: Duration = Duration::from_secs(8);
/// Time for one whole tool call or connection test, all its requests together.
pub const CALL_LIMIT: Duration = Duration::from_secs(25);

/// Which shop software an agent's shop runs.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    Shopify,
    Woocommerce,
}

/// One request to the shop.
#[derive(Clone, Debug)]
pub struct Request {
    pub post: bool,
    pub url: url::Url,
    pub headers: HeaderMap,
    pub body: Vec<u8>,
}

/// What the shop answered, whatever the status: a redirect is not followed.
#[derive(Clone, Debug)]
pub struct Answer {
    pub status: u16,
    /// The start of the body, at most `MAX_ANSWER` bytes.
    pub body: Vec<u8>,
    pub headers: HeaderMap,
}

/// A boxed `Send` future.
pub type Pending<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// How requests reach a shop: the guarded web client in the app, a pretend shop in tests.
pub trait Transport: Sync {
    fn send(&self, request: Request) -> Pending<'_, Result<Answer, Failure>>;
}

/// The guarded web client: public https addresses only, no redirect, bounded size and time.
pub struct Web;

impl Transport for Web {
    fn send(&self, request: Request) -> Pending<'_, Result<Answer, Failure>> {
        Box::pin(async move {
            let body = request.post.then_some(request.body);
            let (answer, headers) = webagent_web_egress::send_keeping_headers(
                &request.url,
                request.headers,
                body,
                LIMIT,
                MAX_ANSWER,
            )
            .await?;
            Ok(Answer {
                status: answer.status,
                body: answer.body,
                headers,
            })
        })
    }
}

/// Why a shop call gave no result. The text is safe to show: it never holds a secret, the
/// shop's own error text or a full address.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Problem {
    /// The shop could not be reached, or answered too late.
    Unreachable(Failure),
    /// The shop refused the stored access (wrong or withdrawn keys).
    Refused,
    /// The shop answered something this code does not understand.
    Unexpected,
    /// What the caller asked for is not valid (unknown item, bad quantity, ...).
    Invalid(&'static str),
    /// The shop asked us to slow down (429).
    Busy(&'static str),
    /// The shop's app lacks a permission; the text names it.
    Permission(&'static str),
}

impl std::fmt::Display for Problem {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Unreachable(failure) => write!(f, "The shop could not be reached ({failure})."),
            Self::Refused => f.write_str(
                "The shop refused the stored access; the owner must check the connection.",
            ),
            Self::Unexpected => f.write_str("The shop gave an answer that could not be read."),
            Self::Invalid(reason) | Self::Permission(reason) | Self::Busy(reason) => {
                f.write_str(reason)
            }
        }
    }
}

impl std::error::Error for Problem {}

/// One variant of a product: what a payment link line names.
#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub struct Variant {
    pub id: String,
    pub title: String,
    /// The price as the shop wrote it, with `currency`.
    pub price: String,
    pub available: bool,
}

/// One product as the model sees it.
#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub struct Product {
    pub id: String,
    pub title: String,
    pub currency: String,
    pub link: Option<String>,
    pub variants: Vec<Variant>,
}

/// One line of a payment link.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Line {
    pub variant_id: String,
    pub quantity: u32,
}

/// A checked payment link.
#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub struct Quote {
    pub payment_link: String,
    /// Goods before any discount, tax and shipping.
    pub subtotal: String,
    pub currency: String,
    /// Whether the code is in the link: the shop knows it as active. Whether it applies to this
    /// cart the payment page shows.
    pub code_in_link: bool,
    /// The code could not be checked (the shop's app may not read discounts), so it is left out.
    pub code_unchecked: bool,
    /// The discount the shop worked out for this cart, when it says (WooCommerce).
    pub discount: Option<String>,
}

/// The shop being called: its software, its host name and the stored access.
#[derive(Clone, Debug)]
pub struct Shop {
    pub kind: Kind,
    /// Host name only, such as `example.myshopify.com`.
    pub host: String,
    /// Shopify: the owner's app's client id and secret. WooCommerce: unused for selling.
    pub client_id: String,
    pub client_secret: String,
    /// Where a Shopify access token is kept between calls (the secret's own reference).
    pub token_key: String,
}

/// `text` cut to `MAX_TEXT` characters, control characters removed.
#[must_use]
pub fn bounded(text: &str) -> String {
    text.chars()
        .filter(|c| !c.is_control())
        .take(MAX_TEXT)
        .collect()
}

/// What a shop that answers 429 (too many requests) is reported as.
pub(crate) const BUSY: &str = "The shop is busy; try again shortly.";

/// The longest product page link shown; a longer one is left out rather than cut.
pub const MAX_LINK: usize = 1000;

/// A shop's product page link, only when it is a plain https address of at most `MAX_LINK`
/// characters: a cut or odd link would be broken, so it is left out instead.
#[must_use]
pub fn page_link(text: &str) -> Option<String> {
    if text.len() > MAX_LINK || text.chars().any(char::is_control) {
        return None;
    }
    let link = url::Url::parse(text).ok()?;
    let plain = link.scheme() == "https"
        && link.username().is_empty()
        && link.password().is_none()
        && link.port().is_none()
        && matches!(link.host(), Some(url::Host::Domain(_)));
    plain.then(|| link.to_string())
}

/// Whether `id` is a plain item id: 1 to 20 digits.
#[must_use]
pub fn valid_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= 20 && id.bytes().all(|b| b.is_ascii_digit())
}

/// The lines, checked: 1 to `MAX_LINES`, plain ids, quantities 1 to `MAX_QUANTITY`, no id twice.
pub fn checked_lines(lines: &[Line]) -> Result<(), Problem> {
    if lines.is_empty() || lines.len() > MAX_LINES {
        return Err(Problem::Invalid("Give 1 to 20 lines."));
    }
    let mut seen = std::collections::BTreeSet::new();
    for line in lines {
        if !valid_id(&line.variant_id) || !seen.insert(line.variant_id.as_str()) {
            return Err(Problem::Invalid(
                "Each line needs a different variant_id from shop_products.",
            ));
        }
        if line.quantity == 0 || line.quantity > MAX_QUANTITY {
            return Err(Problem::Invalid("Each quantity must be 1 to 99."));
        }
    }
    Ok(())
}

/// Search the shop for `query` (or read product `id`), at most `limit` products.
pub async fn products(
    transport: &dyn Transport,
    shop: &Shop,
    query: Option<&str>,
    id: Option<&str>,
    limit: usize,
) -> Result<Vec<Product>, Problem> {
    let limit = limit.clamp(1, MAX_PRODUCTS);
    if id.is_some_and(|id| !valid_id(id)) {
        return Err(Problem::Invalid(
            "product_id must be an id from shop_products.",
        ));
    }
    match shop.kind {
        Kind::Shopify => shopify::products(transport, shop, query, id, limit).await,
        Kind::Woocommerce => woo::products(transport, shop, query, id, limit).await,
    }
}

/// A payment link for `lines` with `code` (already checked against the owner's list), priced by
/// the shop.
pub async fn checkout(
    transport: &dyn Transport,
    shop: &Shop,
    lines: &[Line],
    code: Option<&str>,
) -> Result<Quote, Problem> {
    checked_lines(lines)?;
    match shop.kind {
        Kind::Shopify => shopify::checkout(transport, shop, lines, code).await,
        Kind::Woocommerce => woo::checkout(transport, shop, lines, code).await,
    }
}

/// Whether the shop answers with the stored access: the page's "Test connection". For Shopify
/// it also checks that discounts can be read.
pub async fn test(transport: &dyn Transport, shop: &Shop) -> Result<(), Problem> {
    match shop.kind {
        Kind::Shopify => shopify::test(transport, shop).await,
        Kind::Woocommerce => products(transport, shop, None, None, 1).await.map(|_| ()),
    }
}

/// The base address of `shop` with `path` (which starts with '/').
fn address(shop: &Shop, path: &str) -> Result<url::Url, Problem> {
    url::Url::parse(&format!("https://{}{path}", shop.host)).map_err(|_| Problem::Unexpected)
}

/// The answer as JSON when its status is 200 to 299.
fn json_of(answer: &Answer) -> Result<serde_json::Value, Problem> {
    match answer.status {
        200..=299 => serde_json::from_slice(&answer.body).map_err(|_| Problem::Unexpected),
        401 | 403 => Err(Problem::Refused),
        429 => Err(Problem::Busy(BUSY)),
        _ => Err(Problem::Unexpected),
    }
}

#[cfg(test)]
mod pretend;
#[cfg(test)]
mod tests;
