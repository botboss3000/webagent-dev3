//! What a connection is, how it stands and when it ends.
use serde::{Deserialize, Serialize};
use webagent_access::outside_access::OutsideAccess;

/// One way in; a connection has exactly one, for exactly one agent.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Way {
    /// A2A: the outside agent asks this agent.
    A2a,
    /// MCP: the outside agent asks this agent.
    McpAgent,
    /// MCP: the outside agent uses this agent's tools itself.
    McpTools,
}

impl Way {
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::A2a => "a2a",
            Self::McpAgent => "mcp_agent",
            Self::McpTools => "mcp_tools",
        }
    }

    #[must_use]
    pub fn parse(value: &str) -> Option<Self> {
        [Self::A2a, Self::McpAgent, Self::McpTools]
            .into_iter()
            .find(|way| way.as_str() == value)
    }

    /// Whether the caller's capability level has this way open.
    #[must_use]
    pub fn open_in(self, access: &OutsideAccess) -> bool {
        match self {
            Self::A2a => access.a2a,
            Self::McpAgent => access.mcp_agent,
            Self::McpTools => access.mcp_tools,
        }
    }
}

/// Why a connection ended. It never opens again; the person allows a new one.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EndReason {
    /// The person cancelled it.
    Person,
    /// The outside agent's app gave it up.
    Client,
    /// The account is gone, not active, or its password or second sign-in step changed.
    AccountChanged,
    /// The account now has more rights on the agent than the person was shown.
    LevelRaised,
    /// A sign-in code or renewal token was used by two holders.
    TokenReuse,
    /// Its time is over.
    Expired,
    /// A fixed token was not used for as long as its person chose.
    Unused,
    /// Somebody who manages the agent cancelled it.
    Manager,
    /// The visitor it belonged to was removed.
    GuestRemoved,
    /// The agent has another short name now, so the address it was made at leads nowhere.
    AddressChanged,
}

impl EndReason {
    const ALL: [Self; 10] = [
        Self::Person,
        Self::Client,
        Self::AccountChanged,
        Self::LevelRaised,
        Self::TokenReuse,
        Self::Expired,
        Self::Unused,
        Self::Manager,
        Self::GuestRemoved,
        Self::AddressChanged,
    ];

    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Person => "person",
            Self::Client => "client",
            Self::AccountChanged => "account_changed",
            Self::LevelRaised => "level_raised",
            Self::TokenReuse => "token_reuse",
            Self::Expired => "expired",
            Self::Unused => "unused",
            Self::Manager => "manager",
            Self::GuestRemoved => "guest_removed",
            Self::AddressChanged => "address_changed",
        }
    }

    #[must_use]
    pub fn parse(value: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|reason| reason.as_str() == value)
    }
}

/// Why an open connection may do nothing now. It goes on by itself when the cause is gone.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Pause {
    /// The app-wide switch is off.
    AppOff,
    /// The caller's level does not have this way open.
    LevelOff,
    /// The account may not use the agent now.
    NoAccess,
}

/// What the outside agent's app says about itself, as the person saw it.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct ClientFacts {
    pub client_id: String,
    pub name: String,
    pub host: String,
    pub return_host: String,
    /// The name and host come from the app's own published document; otherwise only claims.
    pub checked: bool,
}

/// What the person's account was when they pressed Allow.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct Basis {
    /// The account's sign-in generation; it changes with the password and second step.
    pub generation: String,
    pub level: String,
    pub administrator: bool,
}

/// One allowed request, kept sealed under its one-time code until the app collects it.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct Approved {
    pub user_id: String,
    pub agent_id: String,
    pub way: Way,
    pub client: ClientFacts,
    pub basis: Basis,
    pub redirect_uri: String,
    pub code_challenge: String,
    pub resource: String,
    /// Digest of the return cookie of a visitor's browser; none for an account.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub visitor_proof: Option<Vec<u8>>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Connection {
    pub id: String,
    /// The same for every connection this person makes with the same app, agent and way, so a
    /// renewed connection finds its chats again.
    pub line_id: String,
    pub user_id: String,
    pub agent_id: String,
    pub way: Way,
    pub created_at: i64,
    /// Never moves: using or renewing a connection does not make it longer.
    pub expires_at: i64,
    pub last_used_at: Option<i64>,
    /// Seconds without use after which it ends; only a fixed token has one.
    pub unused_after: Option<i64>,
    pub ended: Option<(i64, EndReason)>,
    /// The address the tokens are for.
    pub resource: String,
    pub client: ClientFacts,
    pub basis: Basis,
}

impl Connection {
    /// Why this connection is over at `now`, from its own record alone.
    #[must_use]
    pub fn over(&self, now: i64) -> Option<EndReason> {
        match self.ended {
            Some((_, reason)) => Some(reason),
            None if self.expires_at <= now => Some(EndReason::Expired),
            None => (self.unused_end()? <= now).then_some(EndReason::Unused),
        }
    }

    /// When it ends unless it is used before; none when it may stay unused.
    #[must_use]
    pub fn unused_end(&self) -> Option<i64> {
        let used = self.last_used_at.unwrap_or(self.created_at);
        self.unused_after.map(|after| used + after)
    }
}

/// How a connection stands at this moment.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Standing {
    Open(Box<Connection>),
    Paused(Pause),
    Ended(EndReason),
}

/// Whether the account now has more rights than the person was shown at Allow: it became an
/// administrator, or its level stands above that one in the agent's `order` (highest first).
/// A level that no longer exists cannot be compared, so it counts as raised.
#[must_use]
pub fn raised(basis: &Basis, level: &str, administrator: bool, order: &[String]) -> bool {
    if administrator && !basis.administrator {
        return true;
    }
    if level == basis.level {
        return false;
    }
    let place = |id: &str| order.iter().position(|item| item == id);
    match (place(&basis.level), place(level)) {
        (Some(then), Some(now)) => now < then,
        _ => true,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stored_names_read_back() {
        for way in [Way::A2a, Way::McpAgent, Way::McpTools] {
            assert_eq!(Way::parse(way.as_str()), Some(way));
            assert_eq!(serde_json::to_value(way).unwrap(), way.as_str());
        }
        for reason in EndReason::ALL {
            assert_eq!(EndReason::parse(reason.as_str()), Some(reason));
        }
        assert_eq!(Way::parse("mcp"), None);
    }

    #[test]
    fn each_way_reads_its_own_switch() {
        let ways = [Way::A2a, Way::McpAgent, Way::McpTools];
        for (at, way) in ways.into_iter().enumerate() {
            let access = OutsideAccess {
                a2a: at == 0,
                mcp_agent: at == 1,
                mcp_tools: at == 2,
            };
            for other in ways {
                assert_eq!(other.open_in(&access), other == way);
            }
        }
    }

    #[test]
    fn only_more_rights_count_as_raised() {
        let order = ["operator", "helper", "member", "visitor"].map(str::to_owned);
        let basis = |level: &str, administrator| Basis {
            generation: "g".into(),
            level: level.into(),
            administrator,
        };
        assert!(!raised(&basis("member", false), "member", false, &order));
        assert!(!raised(&basis("member", false), "visitor", false, &order));
        assert!(raised(&basis("member", false), "helper", false, &order));
        assert!(raised(&basis("member", false), "operator", false, &order));
        assert!(raised(&basis("member", false), "member", true, &order));
        assert!(!raised(&basis("operator", true), "operator", false, &order));
        // The level the person saw was removed, or the present one is unknown.
        assert!(raised(&basis("gone", false), "visitor", false, &order));
        assert!(raised(&basis("member", false), "gone", false, &order));
    }
}
