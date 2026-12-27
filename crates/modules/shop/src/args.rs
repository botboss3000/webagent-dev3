//! The tools' arguments, as their tool.json files describe them.
use crate::Line;
use serde::Deserialize;

pub const TOOL_PRODUCTS: &str = "shop_products";
pub const TOOL_CHECKOUT: &str = "shop_checkout";
pub const TOOLS: &[&str] = &[TOOL_PRODUCTS, TOOL_CHECKOUT];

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
