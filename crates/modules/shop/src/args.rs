//! The tools' arguments, as their tool.json files describe them.
use crate::Line;
use serde::Deserialize;

pub const TOOL_PRODUCTS: &str = "shop_products";
pub const TOOL_CHECKOUT: &str = "shop_checkout";
pub const TOOL_ORDER: &str = "shop_order";
pub const TOOL_REFUND: &str = "shop_refund_request";
pub const TOOLS: &[&str] = &[TOOL_PRODUCTS, TOOL_CHECKOUT, TOOL_ORDER, TOOL_REFUND];

/// `shop_products`: words to search for, or one product's id.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProductsArgs {
    #[serde(default)]
    pub query: Option<String>,
    #[serde(default)]
    pub product_id: Option<String>,
    #[serde(default)]
    pub limit: Option<usize>,
}

/// `shop_checkout`: lines and at most one code; never a price.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CheckoutArgs {
    pub lines: Vec<Line>,
    #[serde(default)]
    pub code: Option<String>,
}

/// `shop_order`: an exact order number and, unless the person is signed in with the order's
/// verified address, the order's email address.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrderArgs {
    pub order_number: String,
    #[serde(default)]
    pub email: Option<String>,
}

/// `shop_refund_request`: the signed-in customer's own order, the amount they ask back and
/// their reason, in their own words.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RefundArgs {
    pub order_number: String,
    pub amount: String,
    #[serde(default)]
    pub currency: Option<String>,
    pub reason: String,
}
