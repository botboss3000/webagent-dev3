//! What billing's messages may hold and what the app makes of them: field checks, the sentences
//! of notices and alerts, and which answers carry billing's state. Pure: no socket, no database.
use super::wire::{valid_id, Answer, Body, Refusal};
use crate::billing_link::State;
use serde_json::{json, Value};

/// The last second of the year 9999.
const LAST_TIME: i64 = 253_402_300_799;
/// The most offers, and the most accounts named as buyers.
const MOST_OFFERS: usize = 8;
const MOST_BUYERS: usize = 200;

/// One of billing's messages, its fields checked.
#[derive(Clone, Debug, PartialEq)]
pub enum Message {
    ReadUsage {
        after: i64,
        after_call_id: Option<String>,
    },
    /// As it is stored: only the contract's fields.
    Offers(Value),
    CatalogAccess {
        user: String,
        allowed: bool,
        reason: &'static str,
    },
    GrantTier {
        user: String,
        tier: String,
        until: u64,
        reference: String,
    },
    EndGrant {
        user: String,
        reference: String,
    },
    /// The summary as it is stored, `as_of` included.
    PlanSummary {
        user: String,
        as_of: i64,
        summary: Value,
    },
    Notice {
        user: String,
        kind: String,
        severity: String,
        reference: String,
    },
    Alert {
        kind: String,
        severity: String,
        reference: String,
        /// The six details by name, null when not used.
        details: Value,
    },
}

/// Account ids, tier ids and catalog entry ids.
fn word(text: &str) -> bool {
    (1..=64).contains(&text.len())
        && text
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
}

fn token(text: &str, more: &[u8]) -> bool {
    (1..=128).contains(&text.len())
        && text
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || more.contains(&b))
}

fn reference(text: &str) -> bool {
    token(text, b"._:-")
}

fn model(text: &str) -> bool {
    token(text, b"-._/:")
}

/// `text` as one of `known`.
fn one_of(text: &str, known: &[&'static str]) -> Option<&'static str> {
    known.iter().copied().find(|known| *known == text)
}

type Field<T> = Result<T, Refusal>;

/// Reads fields one by one; the first wrong or missing one is named in the refusal.
struct Fields<'a>(&'a Body);

impl<'a> Fields<'a> {
    fn text(&self, name: &'static str, good: impl Fn(&str) -> bool) -> Field<String> {
        self.0
            .get(name)
            .and_then(Value::as_str)
            .filter(|text| good(text))
            .map(str::to_owned)
            .ok_or(Refusal::field(name))
    }
    fn choice(&self, name: &'static str, known: &[&'static str]) -> Field<&'static str> {
        self.0
            .get(name)
            .and_then(Value::as_str)
            .and_then(|text| one_of(text, known))
            .ok_or(Refusal::field(name))
    }
    fn number(&self, name: &'static str, most: i64) -> Field<i64> {
        self.0
            .get(name)
            .and_then(Value::as_i64)
            .filter(|number| (0..=most).contains(number))
            .ok_or(Refusal::field(name))
    }
    fn flag(&self, name: &'static str) -> Field<bool> {
        self.0
            .get(name)
            .and_then(Value::as_bool)
            .ok_or(Refusal::field(name))
    }
    fn list(&self, name: &'static str, most: usize) -> Field<&'a [Value]> {
        self.0
            .get(name)
            .and_then(Value::as_array)
            .filter(|list| list.len() <= most)
            .map(Vec::as_slice)
            .ok_or(Refusal::field(name))
    }
    /// `read`, or `None` for null; a missing field is wrong.
    fn or_null<T>(
        &self,
        name: &'static str,
        read: impl FnOnce(&Self) -> Field<T>,
    ) -> Field<Option<T>> {
        match self.0.get(name) {
            Some(Value::Null) => Ok(None),
            _ => read(self).map(Some),
        }
    }
    fn time_or_null(&self, name: &'static str) -> Field<Option<i64>> {
        self.or_null(name, |fields| fields.number(name, LAST_TIME))
    }
}

/// Billing's message of type `kind`; `unknown_type` when the app has none of that name.
pub fn read(kind: &str, body: &Body) -> Result<Message, Refusal> {
    let fields = Fields(body);
    match kind {
        "read_usage" => {
            let after = fields.number("after", i64::MAX)?;
            let after_call_id =
                fields.or_null("after_call_id", |f| f.text("after_call_id", valid_id))?;
            // The start has no call, and every other place has one.
            if (after == 0) != after_call_id.is_none() {
                return Err(Refusal::field("after_call_id"));
            }
            Ok(Message::ReadUsage {
                after,
                after_call_id,
            })
        }
        "offers" => offers(&fields),
        "set_catalog_access" => {
            let user = fields.text("user", word)?;
            let allowed = fields.flag("allowed")?;
            let known: &[&str] = if allowed {
                &["none"]
            } else {
                &["no_balance", "used_up"]
            };
            Ok(Message::CatalogAccess {
                user,
                allowed,
                reason: fields.choice("reason", known)?,
            })
        }
        "grant_tier" => Ok(Message::GrantTier {
            user: fields.text("user", word)?,
            tier: fields.text("tier", word)?,
            until: fields.number("until", i64::MAX)?.unsigned_abs(),
            reference: fields.text("reference", reference)?,
        }),
        "end_grant" => Ok(Message::EndGrant {
            user: fields.text("user", word)?,
            reference: fields.text("grant_reference", reference)?,
        }),
        "set_plan_summary" => {
            let as_of = fields.number("as_of", LAST_TIME)?;
            let user = fields.text("user", word)?;
            let cents = |name| fields.number(name, i64::MAX);
            Ok(Message::PlanSummary {
                user,
                as_of,
                summary: json!({"as_of":as_of,
                    "source":fields.choice("source", &["paid", "oneoff", "grant", "none"])?,
                    "allowance_cents":cents("allowance_cents")?,
                    "allowance_used_cents":cents("allowance_used_cents")?,
                    "credit_cents":cents("credit_cents")?,
                    "owed_cents":cents("owed_cents")?,
                    "ready_cents":cents("ready_cents")?,
                    "period_ends":fields.time_or_null("period_ends")?,
                    "renewal":fields
                        .choice("renewal", &["renews", "ends", "payment_failed", "none"])?,
                    "renewal_at":fields.time_or_null("renewal_at")?,
                    "purchases_blocked":fields.flag("purchases_blocked")?}),
            })
        }
        "add_notice" => Ok(Message::Notice {
            user: fields.text("user", word)?,
            kind: fields.text("kind", word)?,
            severity: fields.choice("severity", &["info", "warning"])?.to_owned(),
            reference: fields.text("reference", reference)?,
        }),
        "add_admin_alert" => {
            let severity = fields.choice("severity", &["info", "warning", "critical"])?;
            Ok(Message::Alert {
                kind: fields.text("kind", word)?,
                severity: severity.to_owned(),
                reference: fields.text("reference", reference)?,
                details: json!({
                    "user":fields.or_null("user", |f| f.text("user", word))?,
                    "entry_id":fields.or_null("entry_id", |f| f.text("entry_id", word))?,
                    "model":fields.or_null("model", |f| f.text("model", model))?,
                    "held_id":fields.or_null("held_id", |f| f.text("held_id", valid_id))?,
                    "count":fields.or_null("count", |f| f.number("count", i64::MAX))?,
                    "code":fields.or_null("code", |f| f.text("code", reference))?,
                }),
            })
        }
        _ => Err(Refusal::new("unknown_type")),
    }
}

fn offers(fields: &Fields<'_>) -> Result<Message, Refusal> {
    let wrong = Refusal::field("offers");
    let test_mode = fields.flag("test_mode")?;
    let mut offers: Vec<Value> = Vec::new();
    for offer in fields.list("offers", MOST_OFFERS)? {
        let offer = Fields(offer.as_object().ok_or(wrong)?);
        let code = offer
            .text("code", |code| word(code) && code.len() <= 32)
            .map_err(|_| wrong)?;
        let kind = offer
            .choice("kind", &["plus", "credit"])
            .map_err(|_| wrong)?;
        let label = offer
            .text("label", |label| {
                (1..=40).contains(&label.chars().count()) && !label.chars().any(char::is_control)
            })
            .map_err(|_| wrong)?;
        let renews = offer.flag("renews").map_err(|_| wrong)?;
        if offers.iter().any(|known| known["code"] == code) {
            return Err(wrong);
        }
        offers.push(json!({"code":code,"kind":kind,"label":label,"renews":renews}));
    }
    let buyers = fields.or_null("buyers", |f| f.list("buyers", MOST_BUYERS))?;
    let known = buyers.is_none_or(|buyers| buyers.iter().all(|b| b.as_str().is_some_and(word)));
    // In test mode somebody must be named, or everybody could buy with test payments.
    if !known || (test_mode && buyers.is_none()) {
        return Err(Refusal::field("buyers"));
    }
    Ok(Message::Offers(
        json!({"test_mode":test_mode,"offers":offers,"buyers":buyers}),
    ))
}

/// A notice's severity and sentence; `None`: the app has no sentence for `kind`.
#[must_use]
pub fn notice(kind: &str) -> Option<(&'static str, &'static str)> {
    Some(match kind {
        "allowance_80" => ("info", "You have used 80% of this period's included usage."),
        "allowance_used_credit" => (
            "info",
            "Your included usage is used up; your credit is being used now.",
        ),
        "allowance_used_paused" => (
            "warning",
            "Your included usage is used up, and catalog models are paused. Add credit to continue.",
        ),
        "credit_low" => ("info", "Your credit is running low."),
        "credit_empty" => (
            "warning",
            "Your credit is used up, and catalog models are paused.",
        ),
        "renewal_failed" => (
            "warning",
            "A payment for your plan failed. Your plan stays active for a short time; update your billing details.",
        ),
        "plus_ended" => (
            "info",
            "Your Plus plan has ended; your account is on Free. Your settings are kept.",
        ),
        "paid_plus_ended" => (
            "info",
            "Your paid plan has ended. You still have Plus from the administrator.",
        ),
        "payment_held" => ("info", "We received your payment and are checking it."),
        "payment_refunded" => (
            "warning",
            "A payment was refunded; what it bought has been removed.",
        ),
        "payment_disputed" => (
            "warning",
            "A payment is disputed; what it bought is on hold.",
        ),
        "dispute_won" => (
            "info",
            "A disputed payment was settled; what it bought is back.",
        ),
        "dispute_lost" => (
            "warning",
            "A disputed payment was taken back. What you had already used is owed, and buying is paused. Contact the administrator.",
        ),
        _ => return None,
    })
}

/// An administrator alert's severity and sentence; `None`: the app has no sentence for `kind`.
#[must_use]
pub fn alert(kind: &str) -> Option<(&'static str, &'static str)> {
    Some(match kind {
        "unpriced_model" => (
            "warning",
            "A catalog model was used without a price. Nobody was charged.",
        ),
        "estimated_usage" => (
            "info",
            "A model did not report its usage. These calls were estimated.",
        ),
        "usage_gap" => (
            "critical",
            "Some recorded calls were deleted before billing read them.",
        ),
        "bad_usage_row" => (
            "critical",
            "Some recorded calls could not be read by billing. Nobody was charged for them.",
        ),
        "bad_account_entry" => (
            "warning",
            "The app sent an account entry that billing could not use. The account keeps its last state in billing.",
        ),
        "payment_held" => ("warning", "A payment needs your decision."),
        "late_payment" => (
            "info",
            "A payment was credited late. Plus was given for the rest of the paid period; add credit if that is fair.",
        ),
        "second_plan" => (
            "warning",
            "An account has a second renewing plan. Cancel one at the payment provider.",
        ),
        "plus_refunded" => (
            "warning",
            "A Plus payment was fully refunded. Cancel the plan at the payment provider.",
        ),
        "dispute_opened" => ("warning", "A payment is disputed."),
        "inquiry_opened" => (
            "info",
            "The payment provider asks about a payment. No money was taken.",
        ),
        "dispute_won" => (
            "info",
            "A dispute was won. What the payment bought is back.",
        ),
        "dispute_lost" => (
            "warning",
            "A dispute was lost. The spent part is owed and buying is blocked for this account.",
        ),
        "message_refused" => ("warning", "The app refused a message from billing."),
        "check_needed" => (
            "critical",
            "Billing stopped charging after a restored database. Check the prices, then press Start charging.",
        ),
        "app_too_old" => (
            "critical",
            "An older app version tried to connect. It records no usage for billing.",
        ),
        "provider_unreachable" => (
            "warning",
            "The payment provider could not be reached. Payments may arrive late.",
        ),
        _ => return None,
    })
}

/// `text` followed by the details that are set, in brackets.
#[must_use]
pub fn with_details(text: &str, details: &Value) -> String {
    let set: Vec<String> = [
        ("user", "account"),
        ("entry_id", "entry"),
        ("model", "model"),
        ("held_id", "payment"),
        ("count", "count"),
        ("code", "code"),
    ]
    .into_iter()
    .filter_map(|(name, label)| match &details[name] {
        Value::String(value) => Some(format!("{label} {value}")),
        Value::Number(value) => Some(format!("{label} {value}")),
        _ => None,
    })
    .collect();
    if set.is_empty() {
        return text.to_owned();
    }
    // The alert table holds at most 512 characters.
    format!("{text} ({})", set.join(", "))
        .chars()
        .take(512)
        .collect()
}

/// What an answer says about billing's state; `None` for what it does not carry.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Heard {
    /// The state, why it needs a check, and since when billing charges.
    pub state: Option<(State, Option<String>)>,
    pub charging_since: Option<Option<i64>>,
    pub prices_revision: Option<i64>,
}

/// What the `answer` to a request of type `kind` says about billing's state. `Err`: it should
/// say something and does not, so the answer counts as none.
pub fn heard(kind: &str, answer: &Answer) -> Result<Heard, Refusal> {
    let fields = Fields(&answer.body);
    let state = || -> Field<(State, Option<String>)> {
        let state = fields.text("state", |state| State::named(state).is_some())?;
        let state = State::named(&state).ok_or(Refusal::field("state"))?;
        let reason = match answer.body.get("check_reason") {
            Some(Value::String(reason)) if word(reason) && state == State::CheckNeeded => {
                Some(reason.clone())
            }
            _ => None,
        };
        Ok((state, reason))
    };
    let mut heard = Heard::default();
    if !answer.ok {
        if answer.error() == "revision_conflict" {
            heard.prices_revision = Some(fields.number("revision", i64::MAX)?);
        }
        return Ok(heard);
    }
    match kind {
        "hello" | "service_status" => {
            heard.state = Some(state()?);
            heard.charging_since = Some(fields.time_or_null("charging_since")?);
            heard.prices_revision = Some(fields.number("prices_revision", i64::MAX)?);
        }
        "start_charging" => {
            heard.state = Some(state()?);
            heard.charging_since = Some(fields.time_or_null("charging_since")?);
        }
        "get_prices" | "set_prices" => {
            heard.prices_revision = Some(fields.number("revision", i64::MAX)?);
        }
        "get_rates" => {
            heard.prices_revision = Some(fields.number("prices_revision", i64::MAX)?);
        }
        _ => {}
    }
    Ok(heard)
}

/// What a person reads when billing refuses a link with the final `code`; `None`: the code says
/// nothing about the person, so the link counts as unavailable.
#[must_use]
pub fn link_refused(code: &str) -> Option<&'static str> {
    Some(match code {
        "unknown_offer" => "This is no longer for sale.",
        "already_subscribed" => "You already have Plus. It renews by itself.",
        "plan_unpaid" => {
            "Your last Plus payment failed. Open Billing details and pay the open bill to continue Plus."
        }
        "purchases_blocked" => "Buying is paused for this account. Contact the administrator.",
        "not_a_test_buyer" | "not_charging" => "Billing isn't available for this account yet.",
        "link_refused" => "Billing is unavailable right now.",
        "no_billing_account" => "No billing details yet",
        _ => return None,
    })
}

/// What an administrator reads when billing refuses a request with the final `code`; `None`: the
/// app does not know the code.
#[must_use]
pub fn administrator_refused(code: &str) -> Option<&'static str> {
    Some(match code {
        "bad_request" => "Billing does not accept one of the values.",
        "not_administrator" => {
            "Billing does not know you as an administrator yet. Try again in a minute."
        }
        "revision_conflict" => {
            "Prices changed since you opened this page. Reload and try again."
        }
        "confirm_large_change" => {
            "What owners pay changes to more than three times or less than a third, or from or to zero. Confirm to save it."
        }
        "unpriced_models" => "Some published models have no price yet.",
        "not_enough" => "There is less than you want to take away.",
        "no_allowance_period" => "No plan period runs for this account.",
        "reference_conflict" => {
            "This correction was already made with other values. Reload and check it."
        }
        "unknown_held_payment" => "Billing has no such payment waiting.",
        "already_settled" => "This payment was already decided differently.",
        "not_a_test_buyer" => "In test mode only the listed test buyers can get a payment.",
        _ => return None,
    })
}

#[cfg(test)]
#[path = "messages_tests.rs"]
mod tests;
