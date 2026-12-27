//! Whether a new model call may start as far as its payer goes (`LiveAccess::owner_catalog`),
//! asked at every new call to a catalog model. The agent owner's plan pays, so the owner's plan
//! and balance decide for every caller; only on the built-in Designer the person it works for
//! pays (`webagent_access::billing_link::payer`). It refuses new model calls only: nothing that runs tools, answers approval cards or recovers runs may ask it
//! (`Runtime::run_candidate` does not).
use crate::model_selection::{Candidate, FailureKind, Transport};
use webagent_access::authority::LiveAccess;

/// What the agent's owner reads, who can do something about it.
pub const OWNER_TEXT: &str =
    "Catalog models aren't included in your plan. Connect your own model on the agent's Model page.";
/// What a visitor, member or guest reads.
pub const READER_TEXT: &str = "This agent can't reply right now. Please try again later.";

/// A catalog model call the agent owner's switch refuses. Nothing was sent to a provider.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CatalogBlocked {
    /// The person the call is for is the agent's owner.
    pub owner: bool,
}

impl CatalogBlocked {
    /// The refusal for calls under `access`, or `None` while its payer's catalog models may run.
    /// An access that is not admitted is refused elsewhere, with its own text.
    #[must_use]
    pub fn of(access: &LiveAccess) -> Option<Self> {
        (access.admitted() && !access.owner_catalog.allowed).then(|| Self::under(access))
    }

    /// The refusal for a call to `candidate` under `access`: [`Self::of`] for a catalog model,
    /// and for a model the agent's owner connected where those are closed
    /// (`LiveAccess::own_models_closed`). A local catalog entry is never refused here.
    #[must_use]
    pub fn of_candidate(access: &LiveAccess, candidate: &Candidate) -> Option<Self> {
        if candidate.catalog_model() {
            return Self::of(access);
        }
        (candidate.platform.is_none() && access.admitted() && access.own_models_closed())
            .then(|| Self::under(access))
    }

    fn under(access: &LiveAccess) -> Self {
        Self {
            owner: access.principal.user_id == access.agent_owner_id,
        }
    }

    /// The refusal inside `error`, if that is why the call failed.
    #[must_use]
    pub fn in_error(error: &anyhow::Error) -> Option<Self> {
        error.downcast_ref::<Self>().copied()
    }

    /// The text for the person the call is for.
    #[must_use]
    pub fn text(self) -> &'static str {
        if self.owner {
            OWNER_TEXT
        } else {
            READER_TEXT
        }
    }

    /// This refusal as a model call's error: every caller that knows only provider failures
    /// sees an unavailable model with nothing sent, so its own backup rules apply.
    #[must_use]
    pub fn error(self) -> anyhow::Error {
        crate::provider::typed_failure(FailureKind::ModelUnavailable, false, self.text())
            .context(self)
    }
}

impl std::fmt::Display for CatalogBlocked {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.text())
    }
}

/// The refusal text `message` is, for callers that hold only an error's public text.
#[must_use]
pub fn refusal_text(message: &str) -> Option<&'static str> {
    [OWNER_TEXT, READER_TEXT]
        .into_iter()
        .find(|text| *text == message)
}

/// The text of a refused choice: the owner's plan when the switch refused it, else `general`.
#[must_use]
pub fn choice_refusal(error: &anyhow::Error, general: &'static str) -> &'static str {
    if error.to_string() == OWNER_TEXT {
        OWNER_TEXT
    } else {
        general
    }
}

/// Whether a catalog entry on `transport` counts as a catalog model for the switch. A "Local"
/// entry runs on the installation's own hardware and never does.
#[must_use]
pub fn covers(transport: &Transport) -> bool {
    *transport != Transport::Local
}

impl Candidate {
    /// Whether the owner's switch decides over this model: a Model Catalog entry that is not a
    /// local one. The owner's own connected models never are.
    #[must_use]
    pub fn catalog_model(&self) -> bool {
        self.platform.is_some() && covers(&self.transport)
    }
}
