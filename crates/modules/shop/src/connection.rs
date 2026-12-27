//! An agent's shop connection: what is stored, where, and the checks on what an owner or
//! operator types. The secret is a separate sealed application record named only by
//! `credential_ref`; no projection of this record ever carries it.
use crate::Kind;
use serde::{Deserialize, Serialize};

/// Codes the owner may tick at most, and the longest code.
pub const MAX_CODES: usize = 50;
pub const MAX_CODE: usize = 64;

/// The agent document holding the connection.
#[must_use]
pub fn doc(agent: &str) -> String {
    format!("agent:{agent}:shop")
}

/// The agent document recording change `revision`: who made it and what it was.
#[must_use]
pub fn audit_doc(agent: &str, revision: u64) -> String {
    format!("agent:{agent}:shop_audit:{revision}")
}

/// A new secret's application record name.
#[must_use]
pub fn credential_key(id: &str) -> String {
    format!("shop_credential:{id}")
}

/// What is stored on the agent (sealed with the agent's data).
#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Catalog {
    pub revision: u64,
    pub connection: Option<Connection>,
}

/// The agent's one shop.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Connection {
    pub kind: Kind,
    /// Host name only.
    pub host: String,
    pub enabled: bool,
    /// Codes the agent may offer, as the owner typed them.
    pub offered_codes: Vec<String>,
    /// Empty when no secret is stored.
    pub credential_ref: String,
    pub updated_by: String,
    pub updated_at: u64,
}

/// The secret record: bound to the agent, the shop software and the exact host.
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Secret {
    pub agent_id: String,
    pub kind: Kind,
    pub host: String,
    pub client_id: String,
    pub client_secret: String,
}

impl Secret {
    /// Whether this secret belongs to `connection` of `agent`.
    #[must_use]
    pub fn fits(&self, agent: &str, connection: &Connection) -> bool {
        self.agent_id == agent && self.kind == connection.kind && self.host == connection.host
    }
}

/// The host name in what the owner typed (`https://shop.example` or `shop.example`): a
/// public-looking name with no user, port, path beyond '/', query or fragment.
pub fn host(typed: &str) -> Result<String, &'static str> {
    const WRONG: &str = "Type the shop's https address, such as https://shop.example.com";
    let typed = typed.trim();
    if typed.is_empty() || typed.len() > 255 || typed.chars().any(char::is_control) {
        return Err(WRONG);
    }
    let full = if typed.contains("://") {
        typed.to_owned()
    } else {
        format!("https://{typed}")
    };
    let url = url::Url::parse(&full).map_err(|_| WRONG)?;
    let host = url.domain().ok_or(WRONG)?;
    if url.scheme() != "https"
        || !url.username().is_empty()
        || url.password().is_some()
        || url.port().is_some()
        || !matches!(url.path(), "" | "/")
        || url.query().is_some()
        || url.fragment().is_some()
        || !host.contains('.')
    {
        return Err(WRONG);
    }
    Ok(host.to_ascii_lowercase())
}

/// [`host`] for shop software `kind`. A Shopify shop must be named by its own
/// `<name>.myshopify.com` address, so the client secret only ever goes to Shopify.
pub fn host_for(kind: Kind, typed: &str) -> Result<String, &'static str> {
    let host = host(typed)?;
    if kind == Kind::Shopify {
        let name = host.strip_suffix(".myshopify.com").unwrap_or("");
        let plain = !name.is_empty()
            && name.len() <= 63
            && name
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-');
        if !plain {
            return Err(
                "Type the shop's own Shopify address, such as https://your-shop.myshopify.com",
            );
        }
    }
    Ok(host)
}

/// The codes as they will be stored: trimmed, no empties, no repeats, bounded.
pub fn codes(typed: &[String]) -> Result<Vec<String>, &'static str> {
    let mut out: Vec<String> = Vec::new();
    for code in typed {
        let code = code.trim();
        if code.is_empty() {
            continue;
        }
        if code.len() > MAX_CODE || code.chars().any(|c| c.is_control() || c.is_whitespace()) {
            return Err("A code is too long or has spaces in it.");
        }
        if !out.iter().any(|seen| seen.eq_ignore_ascii_case(code)) {
            out.push(code.to_owned());
        }
    }
    if out.len() > MAX_CODES {
        return Err("Tick at most 50 codes.");
    }
    Ok(out)
}

/// The ticked code `asked` names, in the owner's spelling; `None` when it is not ticked.
#[must_use]
pub fn offered<'a>(connection: &'a Connection, asked: &str) -> Option<&'a str> {
    connection
        .offered_codes
        .iter()
        .find(|code| code.eq_ignore_ascii_case(asked.trim()))
        .map(String::as_str)
}

/// What the page shows: never the secret or its reference.
#[must_use]
pub fn projection(catalog: &Catalog, can_edit: bool) -> serde_json::Value {
    serde_json::json!({
        "revision": catalog.revision,
        "can_edit": can_edit,
        "connection": catalog.connection.as_ref().map(|c| serde_json::json!({
            "kind": c.kind,
            "address": format!("https://{}", c.host),
            "enabled": c.enabled,
            "offered_codes": c.offered_codes,
            "has_secret": !c.credential_ref.is_empty(),
            "updated_at": c.updated_at,
        })),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_plain_https_shop_address_is_kept() {
        assert_eq!(
            host("https://Shop.Example.com/").unwrap(),
            "shop.example.com"
        );
        assert_eq!(host("shop.example.com").unwrap(), "shop.example.com");
        for bad in [
            "http://shop.example.com",
            concat!("https://", "u", ":", "p", "@shop.example.com"),
            "https://shop.example.com:8443",
            "https://shop.example.com/store",
            "https://shop.example.com/?a=1",
            "https://127.0.0.1",
            "https://localhost",
            "",
            "ftp://shop.example.com",
        ] {
            assert!(host(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn a_shopify_secret_only_goes_to_a_myshopify_address() {
        assert_eq!(
            host_for(Kind::Shopify, "https://Mugs-2.myshopify.com").unwrap(),
            "mugs-2.myshopify.com"
        );
        for bad in [
            "https://mugs.example.com",
            "https://myshopify.com",
            "https://a.b.myshopify.com",
            "https://evil.com/.myshopify.com",
            "https://mugs.myshopify.com.evil.com",
        ] {
            assert!(host_for(Kind::Shopify, bad).is_err(), "{bad}");
        }
        assert_eq!(
            host_for(Kind::Woocommerce, "https://mugs.example.com").unwrap(),
            "mugs.example.com"
        );
    }

    #[test]
    fn codes_are_matched_without_case_and_never_shown_as_secret() {
        let kept = codes(&["SAVE10".into(), " save10 ".into(), "".into(), "VIP".into()]).unwrap();
        assert_eq!(kept, ["SAVE10", "VIP"]);
        assert!(codes(&["has space".into()]).is_err());
        let connection = Connection {
            kind: Kind::Shopify,
            host: "a.example".into(),
            enabled: true,
            offered_codes: kept,
            credential_ref: "shop_credential:x".into(),
            updated_by: "u".into(),
            updated_at: 1,
        };
        assert_eq!(offered(&connection, "save10"), Some("SAVE10"));
        assert_eq!(offered(&connection, "SAVE20"), None);
        let shown = projection(
            &Catalog {
                revision: 3,
                connection: Some(connection),
            },
            true,
        )
        .to_string();
        assert!(!shown.contains("shop_credential") && shown.contains("\"has_secret\":true"));
    }
}
