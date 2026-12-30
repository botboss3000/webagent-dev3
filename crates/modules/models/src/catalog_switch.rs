//! Whether a new model call may start as far as its payer goes (`LiveAccess::owner_catalog`),
//! asked at every new call to a catalog model. The agent owner's plan pays, so the owner's plan
//! and balance decide for every caller; only on the built-in Designer the person it works for
//! pays (`webagent_access::billing_link::payer`). It refuses new model calls only: nothing that runs tools, answers approval cards or recovers runs may ask it
//! (`Runtime::run_candidate` does not).
use crate::model_selection::{Candidate, FailureKind, Transport};
use crate::platform_catalog::Entry;
use serde_json::{json, Value};
use webagent_access::authority::LiveAccess;
pub use webagent_access::billing_link::{CatalogReason, OwnerCatalog};
use webagent_access::storage::{RecordCodec, Repository};

/// What the payer reads when the plan has no catalog models.
pub const OWNER_TEXT: &str =
    "Catalog models aren't included in your plan. Connect your own model on the agent's Model page.";
/// What everybody else reads, whatever the reason; also the only text a run, a chat row, an
/// error or a log line holds.
pub const READER_TEXT: &str = "This agent can't reply right now. Please try again later.";
const USED_UP: &str = "Your included usage and credit are used up.";

/// How far the refused work is when the sentence is read.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stage {
    /// A run waits and continues by itself.
    Paused,
    /// A run waited so long that only a person continues it.
    Expired,
    /// Nothing waits: a message or a choice was refused.
    Refused,
}

/// Who reads the sentence.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reader {
    /// The person who pays for the agent's calls.
    Payer {
        /// Credit is for sale to them now.
        can_buy: bool,
        /// Their tier is above Free.
        given_plus: bool,
    },
    /// Anybody else: never told the reason, a plan or credit.
    Other,
}

/// The one place the app words a refused catalog model.
#[must_use]
pub fn text(reason: CatalogReason, stage: Stage, reader: Reader) -> &'static str {
    let Reader::Payer {
        can_buy,
        given_plus,
    } = reader
    else {
        return READER_TEXT;
    };
    match (reason, stage) {
        (CatalogReason::NotIncluded, _) => OWNER_TEXT,
        (CatalogReason::AdminsOnly, _) => {
            "This model isn't available for your account. Choose another model."
        }
        (CatalogReason::NoBalance, _) => match (given_plus, can_buy) {
            (false, true) => {
                "Catalog models need Plus or credit. Add credit, upgrade, or connect your own model."
            }
            (false, false) => "Catalog models need Plus or credit. Connect your own model.",
            (true, true) => "Catalog models need credit. Add credit, or connect your own model.",
            (true, false) => "Catalog models need credit. Connect your own model.",
        },
        (CatalogReason::UsedUp, Stage::Paused) if can_buy => {
            "Your included usage and credit are used up. Add credit and this chat continues by itself."
        }
        (CatalogReason::UsedUp, Stage::Paused) => {
            "Your included usage and credit are used up. This chat continues by itself when you \
             have usage again."
        }
        (CatalogReason::UsedUp, Stage::Expired) if can_buy => {
            "Your included usage and credit are used up. Add credit, then press Resume."
        }
        (CatalogReason::UsedUp, Stage::Refused) if can_buy => {
            "Your included usage and credit are used up. Add credit, then send your message again."
        }
        (CatalogReason::UsedUp, _) => USED_UP,
        (CatalogReason::BillingAway, Stage::Paused) => {
            "Catalog models are temporarily unavailable. This chat continues by itself."
        }
        (CatalogReason::BillingAway, Stage::Expired) => {
            "Catalog models are temporarily unavailable. Press Resume to try again."
        }
        (CatalogReason::BillingAway, Stage::Refused) => {
            "Catalog models are temporarily unavailable. Please try again later."
        }
    }
}

/// The few words beside a catalog model its payer cannot use now. Only the payer reads them.
#[must_use]
pub fn label(reason: CatalogReason, reader: Reader) -> Option<&'static str> {
    let Reader::Payer { given_plus, .. } = reader else {
        return None;
    };
    Some(match reason {
        CatalogReason::NoBalance | CatalogReason::UsedUp if given_plus => "Needs credit",
        CatalogReason::NoBalance | CatalogReason::UsedUp => "Needs Plus or credit",
        CatalogReason::NotIncluded => "Not in your plan",
        CatalogReason::BillingAway | CatalogReason::AdminsOnly => "Not available now",
    })
}

const REASONS: [CatalogReason; 5] = [
    CatalogReason::NotIncluded,
    CatalogReason::NoBalance,
    CatalogReason::UsedUp,
    CatalogReason::BillingAway,
    CatalogReason::AdminsOnly,
];

/// The reason a run's record holds under its serialized name.
#[must_use]
pub fn stored_reason(name: &Value) -> Option<CatalogReason> {
    REASONS.into_iter().find(|reason| json!(reason) == *name)
}

/// Whether `sentence` tells its reader to add credit, so the page offers the button.
#[must_use]
pub fn offers_credit(sentence: &str) -> bool {
    refusal_text(sentence).is_some_and(|sentence| sentence.contains("Add credit"))
}

/// `user` as the payer who reads a sentence now.
pub async fn payer_reader<C: RecordCodec>(
    access: &Repository<'_, C>,
    user: &str,
) -> anyhow::Result<Reader> {
    let account = access
        .account_by_id(user)
        .await?
        .ok_or_else(|| anyhow::anyhow!("Account not found"))?;
    let tier = webagent_access::Principal::from_account(&account)?.tier_id;
    Ok(Reader::Payer {
        can_buy: access.can_buy(user).await?,
        given_plus: tier != webagent_access::FREE_TIER,
    })
}

/// A catalog model call its payer's plan or balance refuses. Nothing was sent to a provider.
/// Printed as an error it is always [`READER_TEXT`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CatalogBlocked {
    /// The person the call is for is the one who pays.
    pub owner: bool,
    pub reason: CatalogReason,
    /// The account whose plan and balance decide; empty when nobody can pay.
    pub payer: String,
    /// The person the call is for has a tier above Free.
    pub above_free: bool,
}

impl CatalogBlocked {
    /// The refusal for calls under `access`, or `None` while its payer's catalog models may run.
    /// An access that is not admitted is refused elsewhere, with its own text.
    #[must_use]
    pub fn of(access: &LiveAccess) -> Option<Self> {
        (access.admitted() && !access.owner_catalog.allowed).then(|| {
            let reason = access.owner_catalog.reason;
            Self::under(access, reason.unwrap_or(CatalogReason::NotIncluded))
        })
    }

    /// The refusal for a call to `candidate` under `access`: [`Self::of`] for a catalog model,
    /// and for a model the agent's owner connected where those are closed
    /// (`LiveAccess::own_models_closed`). A local catalog entry is never refused here.
    #[must_use]
    pub fn of_candidate(access: &LiveAccess, candidate: &Candidate) -> Option<Self> {
        if candidate.catalog_model() {
            return Self::of(access);
        }
        (candidate.platform.is_none() && access.own_models_closed())
            .then(|| Self::of_choice(access))
            .flatten()
    }

    /// The refusal for a call to the published catalog `entry` under `access`: a model closed to
    /// its payer whatever they pay ([`closed`]) first, so nobody is told to pay for it.
    #[must_use]
    pub fn of_entry(access: &LiveAccess, entry: &Entry) -> Option<Self> {
        if access.admitted() && closed(&access.owner_catalog, entry) {
            return Some(Self::under(access, CatalogReason::AdminsOnly));
        }
        covers(&entry.transport).then(|| Self::of(access)).flatten()
    }

    /// The refusal behind a choice the switch refused under `access`, whichever model it was.
    #[must_use]
    pub fn of_choice(access: &LiveAccess) -> Option<Self> {
        // Credit does not open an own model that is closed, so while catalog models may run the
        // refusal is about the model, and nothing waits for a balance.
        let closed = access.admitted() && access.own_models_closed();
        Self::of(access).or_else(|| closed.then(|| Self::under(access, CatalogReason::AdminsOnly)))
    }

    fn under(access: &LiveAccess, reason: CatalogReason) -> Self {
        Self {
            owner: access.principal.user_id == access.payer_id,
            reason,
            payer: access.payer_id.clone(),
            above_free: access.principal.tier_id != webagent_access::FREE_TIER,
        }
    }

    /// The refusal inside `error`, if that is why the call failed.
    #[must_use]
    pub fn in_error(error: &anyhow::Error) -> Option<&Self> {
        error.downcast_ref::<Self>()
    }

    /// The text for the person the call is for, when nothing waits. It offers no credit;
    /// [`refused_text`] asks whether they can buy some.
    #[must_use]
    pub fn text(&self) -> &'static str {
        self.refused(false)
    }

    fn refused(&self, can_buy: bool) -> &'static str {
        let reader = if self.owner {
            Reader::Payer {
                can_buy,
                given_plus: self.above_free,
            }
        } else {
            Reader::Other
        };
        text(self.reason, Stage::Refused, reader)
    }

    /// This refusal as a model call's error: every caller that knows only provider failures
    /// sees an unavailable model with nothing sent, so its own backup rules apply.
    #[must_use]
    pub fn error(self) -> anyhow::Error {
        crate::provider::typed_failure(FailureKind::ModelUnavailable, false, READER_TEXT)
            .context(self)
    }
}

impl std::fmt::Display for CatalogBlocked {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(READER_TEXT)
    }
}

/// The sentence for the person whose message or choice `error` refused, if the switch did.
pub async fn refused_text<C: RecordCodec>(
    access: &Repository<'_, C>,
    error: &anyhow::Error,
) -> Option<&'static str> {
    let blocked = CatalogBlocked::in_error(error)?;
    let sold = matches!(
        blocked.reason,
        CatalogReason::NoBalance | CatalogReason::UsedUp
    );
    // Without an answer the sentence only leaves the offer out.
    let can_buy = blocked.owner && sold && access.can_buy(&blocked.payer).await.unwrap_or(false);
    Some(blocked.refused(can_buy))
}

/// The refusal sentence `message` is, for callers that hold only an error's public text.
#[must_use]
pub fn refusal_text(message: &str) -> Option<&'static str> {
    let payers = [(true, true), (true, false), (false, true), (false, false)].map(
        |(can_buy, given_plus)| Reader::Payer {
            can_buy,
            given_plus,
        },
    );
    REASONS
        .into_iter()
        .flat_map(|reason| {
            [Stage::Paused, Stage::Expired, Stage::Refused].map(|stage| (reason, stage))
        })
        .flat_map(|(reason, stage)| payers.map(|reader| text(reason, stage, reader)))
        .chain([READER_TEXT])
        .find(|text| *text == message)
}

/// `message` for anybody who is not reading the chat itself (an outside agent, a tool result, an
/// automation, a log line): a sentence of the switch becomes the neutral one, whoever pays.
#[must_use]
pub fn neutral(message: &str) -> &str {
    refusal_text(message).map_or(message, |_| READER_TEXT)
}

/// The text of a refused choice: the switch's sentence when it refused it, else `general`.
#[must_use]
pub fn choice_refusal(error: &anyhow::Error, general: &'static str) -> &'static str {
    refusal_text(&error.to_string()).unwrap_or(general)
}

/// Whether a catalog entry on `transport` counts as a catalog model for the switch. A "Local"
/// entry runs on the installation's own hardware and never does.
#[must_use]
pub fn covers(transport: &Transport) -> bool {
    *transport != Transport::Local
}

/// Whether the published `entry` is for administrators only and the payer behind `catalog` is
/// none. A "Local" entry is never closed.
#[must_use]
pub fn closed(catalog: &OwnerCatalog, entry: &Entry) -> bool {
    covers(&entry.transport)
        && catalog.closes(
            entry.administrators_only,
            entry.transport.provider_id().is_bridge(),
        )
}

/// Whether the payer behind `catalog` may choose the published `entry` for their agents.
#[must_use]
pub fn offered(catalog: &OwnerCatalog, entry: &Entry) -> bool {
    !covers(&entry.transport) || (catalog.included && !closed(catalog, entry))
}

impl Candidate {
    /// Whether the owner's switch decides over this model: a Model Catalog entry that is not a
    /// local one. The owner's own connected models never are.
    #[must_use]
    pub fn catalog_model(&self) -> bool {
        self.platform.is_some() && covers(&self.transport)
    }
}
