//! `shop_order`: one order's status, read only. Who may see what is decided here, on the
//! server, never by the model:
//!
//! - An exact order number and the order's email address (typed, or the signed-in person's
//!   verified address in a chat with nobody else) give a short status: state, payment, refund
//!   and delivery.
//! - Items and tracking only when the signed-in person's verified address is the order's and
//!   nobody else is in the chat (everyone in a chat sees a tool's result).
//! - An address or phone number is never asked for and never shown.
//! - "Not found" and "does not match" give the same answer; failed tries are counted per person,
//!   per order email at this agent and per agent (`tries`), taken before the shop is asked.
use crate::{bounded, Kind, Problem, Shop, Transport};
use serde::Serialize;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use webagent_host_core::StoreCore;

/// The one answer for an order that is not there and for one whose address does not match.
pub const NOT_FOUND: &str = "No order matches that order number and email address.";
/// The answer once a limit of failed tries is reached.
pub const TOO_MANY: &str =
    "Too many order look-ups that did not match. Try again in an hour, or contact the shop.";
/// Failed tries allowed in one hour.
pub const PERSON_TRIES: u64 = 5;
pub const EMAIL_TRIES: u64 = 5;
pub const AGENT_TRIES: u64 = 30;
/// The counting window, in seconds.
pub const WINDOW: u64 = 60 * 60;
/// The longest order number typed.
pub const MAX_NUMBER: usize = 30;
/// The most items and tracking entries shown.
const MAX_ITEMS: usize = 20;
const MAX_TRACKING: usize = 5;

/// One ordered item: name and quantity, nothing else.
#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub struct Item {
    pub name: String,
    pub quantity: u64,
}

/// One parcel's tracking.
#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub struct Tracking {
    pub company: String,
    pub number: String,
    /// Only a plain https link.
    pub link: Option<String>,
}

/// What the shop told us about one order, before anyone is shown anything.
#[derive(Clone, Debug, Default)]
pub struct Raw {
    /// The order number as the shop shows it, such as `#1001`, `ACME1001` or `1001`.
    pub number: String,
    /// The order's email address, lower case; empty when the shop gave none.
    pub email: String,
    pub state: String,
    pub paid: String,
    pub refund: String,
    pub delivery: String,
    pub items: Vec<Item>,
    pub tracking: Vec<Tracking>,
    /// The order's total and what was refunded so far, when the shop gave both plainly.
    pub money: Option<Money>,
}

/// An order's money, in whole smallest units of its currency (`crate::money`).
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Money {
    pub currency: String,
    pub total: u64,
    pub refunded: u64,
}

impl Money {
    /// `total` and `refunded` as the shop wrote them, in `currency`; `None` when anything is
    /// unclear, so nothing is presented as checked against a guess.
    #[must_use]
    pub fn read(currency: &str, total: &str, refunded: &str) -> Option<Self> {
        if !crate::money::valid_currency(currency) {
            return None;
        }
        let places = crate::money::places(currency);
        let total = crate::money::parse(total.trim(), places)?;
        let refunded = crate::money::parse(refunded.trim(), places)?;
        (refunded <= total).then(|| Self {
            currency: currency.to_owned(),
            total,
            refunded,
        })
    }

    /// What can still be refunded.
    #[must_use]
    pub fn left(&self) -> u64 {
        self.total - self.refunded
    }
}

/// What a customer is shown.
#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub struct Order {
    pub number: String,
    /// Such as "open", "cancelled", "completed".
    pub state: String,
    /// Such as "paid", "not paid", "pending".
    pub paid: String,
    /// "none", "partly refunded" or "refunded".
    pub refund: String,
    /// Such as "not sent yet", "sent", "delivered"; "unknown" when the shop does not say.
    pub delivery: String,
    /// Only for the order's own verified owner, alone in the chat.
    pub items: Option<Vec<Item>>,
    pub tracking: Option<Vec<Tracking>>,
}

/// The outcome of one look-up.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Found {
    Shown(Order),
    /// Not there, or the address does not match: counted as a failed try.
    NoMatch,
    /// The order is there but the shop gave no email address for it: the same answer to the
    /// customer, not counted (it is not the customer's mistake).
    NoEmail,
}

/// An order number as typed, kept as typed: letters, digits, `#` and `-`, at most
/// `MAX_NUMBER` characters, with at least one letter or digit. Strict, because it goes into the
/// Shopify search text.
#[must_use]
pub fn number(typed: &str) -> Option<String> {
    let typed = typed.trim();
    let plain = !typed.is_empty()
        && typed.len() <= MAX_NUMBER
        && typed
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '#' || c == '-')
        && typed.chars().any(|c| c.is_ascii_alphanumeric());
    plain.then(|| typed.to_owned())
}

/// `number` without case, `#` and `-`.
#[must_use]
pub fn plain_number(number: &str) -> String {
    number
        .chars()
        .filter(char::is_ascii_alphanumeric)
        .map(|c| c.to_ascii_lowercase())
        .collect()
}

/// An email address as typed, lower case, or `None` when it is not one.
#[must_use]
pub fn email(typed: &str) -> Option<String> {
    let email = typed.trim().to_lowercase();
    let (name, domain) = email.split_once('@')?;
    let plain = !name.is_empty()
        && domain.contains('.')
        && email.len() <= 254
        && !email.chars().any(|c| c.is_whitespace() || c.is_control());
    plain.then_some(email)
}

/// Whether the shop's order number is the one asked for: the same without case, `#` and `-`,
/// or, when only digits were typed, the same digits (a shop's prefix or suffix left out).
#[must_use]
pub fn same_number(shop: &str, asked: &str) -> bool {
    let asked = plain_number(asked);
    if plain_number(shop) == asked {
        return true;
    }
    let digits: String = shop.chars().filter(char::is_ascii_digit).collect();
    asked.bytes().all(|b| b.is_ascii_digit()) && digits == asked
}

/// Which addresses a look-up may use. `alone` is whether the person who asked is the only person
/// in the chat (when that cannot be told, the caller passes false). In a chat with others the
/// verified address is never used: everyone there sees the answer.
#[must_use]
pub fn addresses(
    alone: bool,
    typed: Option<String>,
    verified: Option<String>,
) -> (Option<String>, Option<String>) {
    (typed, verified.filter(|_| alone))
}

/// The customer's view of `raw`. `asked` is the address the customer typed, `verified` the
/// signed-in person's verified address (already `None` in a shared chat, [`addresses`]).
#[must_use]
pub fn shown(raw: Raw, asked_number: &str, asked: Option<&str>, verified: Option<&str>) -> Found {
    if !same_number(&raw.number, asked_number) {
        return Found::NoMatch;
    }
    if raw.email.is_empty() {
        return Found::NoEmail;
    }
    let owner = verified == Some(raw.email.as_str());
    if !owner && asked != Some(raw.email.as_str()) {
        return Found::NoMatch;
    }
    Found::Shown(Order {
        number: bounded(&raw.number),
        state: raw.state,
        paid: raw.paid,
        refund: raw.refund,
        delivery: raw.delivery,
        items: owner.then(|| raw.items.into_iter().take(MAX_ITEMS).collect()),
        tracking: owner.then(|| raw.tracking.into_iter().take(MAX_TRACKING).collect()),
    })
}

/// Look up order `number` (already checked by [`number`]) and decide what may be shown.
///
/// # Errors
/// The shop's problems.
pub async fn order(
    transport: &dyn Transport,
    shop: &Shop,
    number: &str,
    asked: Option<&str>,
    verified: Option<&str>,
) -> Result<Found, Problem> {
    let raw = raw(transport, shop, number).await?;
    Ok(raw.map_or(Found::NoMatch, |raw| shown(raw, number, asked, verified)))
}

/// Order `number` (already checked by [`number`]) as the shop has it, before anyone is shown
/// anything; `None` when the shop has no such order.
///
/// # Errors
/// The shop's problems.
pub async fn raw(
    transport: &dyn Transport,
    shop: &Shop,
    number: &str,
) -> Result<Option<Raw>, Problem> {
    match shop.kind {
        Kind::Shopify => crate::shopify::order(transport, shop, number).await,
        Kind::Woocommerce => crate::woo::order(transport, shop, number).await,
    }
}

/// Text from the shop, bounded, as a status word.
pub(crate) fn word(text: &str) -> String {
    bounded(&text.to_lowercase().replace('_', " "))
}

/// Counting of failed look-ups, in the application store. A try is taken before the shop is
/// asked, in one write per record, and given back when the order matched or the shop failed,
/// so calls made together cannot all pass one check.
pub mod tries {
    use super::{json, Digest, Sha256, StoreCore, Value};
    use super::{AGENT_TRIES, EMAIL_TRIES, PERSON_TRIES, WINDOW};
    use anyhow::Result;

    /// Every try record's key starts so; the sweep's own record does not.
    pub const PREFIX: &str = "shop_order_tries:";
    const SWEEP: &str = "shop_order_tries_sweep";

    /// The records a look-up counts against. A typed address counts per person, per address at
    /// this agent (only as a digest) and per agent. A look-up by the person's own verified
    /// address alone counts only per person: it can only ever show that person's own orders, so
    /// it must not use up what other customers of the agent or that address need.
    #[must_use]
    pub fn keys(agent: &str, person: &str, typed: Option<&str>) -> Vec<(String, u64)> {
        let mut keys = vec![(format!("shop_order_tries:person:{person}"), PERSON_TRIES)];
        if let Some(email) = typed {
            let digest = hex::encode(Sha256::digest(format!("shop-order-email:{agent}:{email}")));
            keys.push((
                format!("shop_order_tries:email:{agent}:{digest}"),
                EMAIL_TRIES,
            ));
            keys.push((format!("shop_order_tries:agent:{agent}"), AGENT_TRIES));
        }
        keys
    }

    fn count(stored: Option<&Value>, now: u64) -> (u64, u64) {
        match stored.and_then(|value| Some((value["since"].as_u64()?, value["count"].as_u64()?))) {
            Some((since, count)) if now < since + WINDOW => (since, count),
            _ => (now, 0),
        }
    }

    /// Take one try from every record, refusing at a limit (and giving back what was already
    /// taken). True when the look-up may go ahead.
    ///
    /// # Errors
    /// Storage errors.
    pub async fn take(store: &StoreCore, keys: &[(String, u64)], now: u64) -> Result<bool> {
        sweep(store, now).await?;
        for (i, (key, limit)) in keys.iter().enumerate() {
            let taken = store
                .update(key, |stored| {
                    let (since, count) = count(stored.as_ref(), now);
                    if count >= *limit {
                        return (stored, false);
                    }
                    let value = json!({"key": key, "since": since, "count": count + 1});
                    (Some(value), true)
                })
                .await?;
            if !taken {
                give_back(store, &keys[..i], now).await?;
                return Ok(false);
            }
        }
        Ok(true)
    }

    /// Remove records whose hour has ended, at most once an hour (docs/shop.md "Few tries"): a
    /// record left by a mismatch is otherwise kept until the same key is used again, and every
    /// new guest or mistyped address would leave one more. Each record carries its own key.
    ///
    /// # Errors
    /// Storage errors.
    pub async fn sweep(store: &StoreCore, now: u64) -> Result<()> {
        let due = |stored: Option<&Value>| {
            stored
                .and_then(|value| value["at"].as_u64())
                .is_none_or(|at| now >= at + WINDOW)
        };
        if !due(store.get(SWEEP).await?.as_ref()) {
            return Ok(());
        }
        let claimed = store
            .update(SWEEP, |stored| {
                if due(stored.as_ref()) {
                    (Some(json!({"at": now})), true)
                } else {
                    (stored, false)
                }
            })
            .await?;
        if !claimed {
            return Ok(());
        }
        for record in store.list(PREFIX).await? {
            let Some(key) = record["key"].as_str() else {
                continue;
            };
            // Checked again in the write, so a try taken meanwhile is kept.
            store
                .update(key, |stored| match count(stored.as_ref(), now) {
                    (_, 0) => (None, ()),
                    _ => (stored, ()),
                })
                .await?;
        }
        Ok(())
    }

    /// Give back a try taken by [`take`]: the order matched, or the shop could not answer.
    ///
    /// # Errors
    /// Storage errors.
    pub async fn give_back(store: &StoreCore, keys: &[(String, u64)], now: u64) -> Result<()> {
        for (key, _) in keys {
            store
                .update(key, |stored| {
                    let (since, count) = count(stored.as_ref(), now);
                    match count {
                        0 | 1 => (None, ()),
                        _ => (
                            Some(json!({"key": key, "since": since, "count": count - 1})),
                            (),
                        ),
                    }
                })
                .await?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn raw() -> Raw {
        Raw {
            number: "#1001".into(),
            email: "ann@example.com".into(),
            state: "open".into(),
            paid: "paid".into(),
            refund: "none".into(),
            delivery: "sent".into(),
            items: vec![Item {
                name: "Blue mug".into(),
                quantity: 2,
            }],
            tracking: vec![Tracking {
                company: "Post".into(),
                number: "X1".into(),
                link: None,
            }],
            money: None,
        }
    }

    fn order_of(found: Found) -> Order {
        match found {
            Found::Shown(order) => order,
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn numbers_and_addresses_are_read_plainly() {
        for typed in ["1001", " #1001 ", "ACME1001", "1001-EU", "#acme-1001"] {
            assert_eq!(number(typed).as_deref(), Some(typed.trim()), "{typed}");
        }
        for odd in [
            "",
            "#",
            "-#-",
            "10 01",
            "1001 OR 1",
            "1001\"",
            "name:1",
            &"1".repeat(31),
        ] {
            assert_eq!(number(odd), None, "{odd}");
        }
        assert_eq!(
            email(" Ann@Example.COM ").as_deref(),
            Some("ann@example.com")
        );
        for odd in ["ann", "@example.com", "ann@example", "a nn@example.com"] {
            assert_eq!(email(odd), None, "{odd}");
        }
    }

    #[test]
    fn shop_prefixes_and_suffixes_are_matched_without_case_hash_or_dash() {
        assert!(same_number("ACME1001", "acme1001"));
        assert!(same_number("ACME1001", "#ACME-1001"));
        assert!(same_number("1001-EU", "1001eu"));
        assert!(same_number("ACME1001", "1001"));
        assert!(same_number("#1001", "1001"));
        assert!(!same_number("ACME1001", "acme100"));
        assert!(!same_number("ACME1001", "BETA1001"));
        assert!(!same_number("#10011", "1001"));
        assert!(!same_number("#1001", "100"));
    }

    #[test]
    fn the_typed_address_gives_a_short_status_and_only_the_verified_owner_sees_more() {
        let short = order_of(shown(raw(), "1001", Some("ann@example.com"), None));
        assert_eq!(
            (short.state.as_str(), short.refund.as_str()),
            ("open", "none")
        );
        assert!(short.items.is_none() && short.tracking.is_none());
        let other = order_of(shown(
            raw(),
            "1001",
            Some("ann@example.com"),
            Some("bob@example.com"),
        ));
        assert!(other.items.is_none());
        let owner = order_of(shown(raw(), "1001", None, Some("ann@example.com")));
        assert_eq!(owner.items.unwrap()[0].quantity, 2);
        assert_eq!(owner.tracking.unwrap()[0].number, "X1");
    }

    #[test]
    fn in_a_chat_with_others_the_verified_address_is_never_used() {
        // Another participant asks: the run is theirs, but everyone in the chat sees the answer.
        let (typed, verified) = addresses(false, None, Some("ann@example.com".into()));
        assert_eq!(
            shown(raw(), "1001", typed.as_deref(), verified.as_deref()),
            Found::NoMatch
        );
        let (typed, verified) = addresses(
            false,
            Some("ann@example.com".into()),
            Some("ann@example.com".into()),
        );
        let short = order_of(shown(raw(), "1001", typed.as_deref(), verified.as_deref()));
        assert!(
            short.items.is_none() && short.tracking.is_none(),
            "short status only"
        );
        let (_, verified) = addresses(true, None, Some("ann@example.com".into()));
        assert_eq!(verified.as_deref(), Some("ann@example.com"));
    }

    #[test]
    fn a_wrong_address_or_number_shows_nothing_and_a_missing_address_is_not_counted() {
        assert_eq!(
            shown(raw(), "1001", Some("bob@example.com"), None),
            Found::NoMatch
        );
        assert_eq!(
            shown(raw(), "1001", None, Some("bob@example.com")),
            Found::NoMatch
        );
        assert_eq!(shown(raw(), "1001", None, None), Found::NoMatch);
        assert_eq!(
            shown(raw(), "10011", Some("ann@example.com"), None),
            Found::NoMatch
        );
        let no_email = Raw {
            email: String::new(),
            ..raw()
        };
        assert_eq!(
            shown(no_email, "1001", Some("ann@example.com"), None),
            Found::NoEmail
        );
    }

    #[test]
    fn the_records_a_look_up_counts_against() {
        let typed = tries::keys("a", "p", Some("ann@example.com"));
        assert_eq!(typed.len(), 3);
        assert!(
            typed.iter().all(|(key, _)| !key.contains("ann")),
            "the address is never stored"
        );
        assert!(typed
            .iter()
            .any(|(key, _)| key.starts_with("shop_order_tries:email:a:")));
        assert_ne!(
            typed[1].0,
            tries::keys("b", "p", Some("ann@example.com"))[1].0
        );
        // The verified address alone: only the person's own record.
        assert_eq!(tries::keys("a", "p", None).len(), 1);
    }
}
