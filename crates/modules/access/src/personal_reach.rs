//! PERSONAL-REACH (security-spec DATA-14): what a tool may reach when it acts with the rights
//! of the person it runs for: their chats, their agents, their saved files, saved keys and
//! website sign-ins, and their own account and app settings. On the person's own agent or an
//! administrator's agent, all of it. On another owner's agent, only what came through agents
//! of that same owner, so one owner's agent never uses what the person did with another
//! owner's agents, or with their own. Every tool family asks this one rule.
use crate::authority::LiveAccess;

/// See the module comment.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum PersonalReach {
    /// The person's own agent, or an agent an administrator owns.
    All,
    /// Another owner's agent: only what came through agents of this owner. Empty when the
    /// agent's owner could not be read, which reaches nothing.
    Owner(String),
}

impl PersonalReach {
    /// The reach of an agent owned by `agent_owner`, whose tier is `owner_tier_id`, for
    /// `person`. An unreadable owner (empty) reaches nothing.
    #[must_use]
    pub fn of(person: &str, agent_owner: &str, owner_tier_id: &str) -> Self {
        if !agent_owner.is_empty()
            && (agent_owner == person || owner_tier_id == crate::ADMINISTRATOR_TIER)
        {
            Self::All
        } else {
            Self::Owner(agent_owner.to_owned())
        }
    }

    /// Whether something that came through an agent of `owner` is in reach: a chat (its
    /// agent's owner), an agent (its owner), or a saved file, key or website sign-in (the
    /// owner recorded when it was saved). `None` is something with no owner: saved before
    /// owners were recorded, or the person's own account and the app's settings. Only
    /// [`Self::All`] reaches it.
    #[must_use]
    pub fn admits(&self, owner: Option<&str>) -> bool {
        match self {
            Self::All => true,
            Self::Owner(agent_owner) => {
                !agent_owner.is_empty() && owner == Some(agent_owner.as_str())
            }
        }
    }

    /// Whether everything the person has is in reach.
    #[must_use]
    pub fn all(&self) -> bool {
        *self == Self::All
    }
}

impl LiveAccess {
    /// The [`PersonalReach`] of tools on this agent acting for this access's person.
    #[must_use]
    pub fn personal_reach(&self) -> PersonalReach {
        PersonalReach::of(
            &self.principal.user_id,
            &self.agent_owner_id,
            &self.owner_tier_id,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::PersonalReach;

    #[test]
    fn own_and_administrators_agents_reach_everything() {
        for reach in [
            PersonalReach::of("alice", "alice", "free"),
            PersonalReach::of("alice", "admin", "administrator"),
            PersonalReach::of("admin", "admin", "administrator"),
        ] {
            assert_eq!(reach, PersonalReach::All);
            assert!(reach.all());
            for owner in [None, Some("alice"), Some("bob"), Some("admin"), Some("")] {
                assert!(reach.admits(owner), "{owner:?}");
            }
        }
    }

    #[test]
    fn another_owners_agent_reaches_only_that_owners_things() {
        // Bob's tier does not matter (only an administrator owner widens the reach), and an
        // administrator chatting with Bob's agent gets no wider reach than anyone else.
        for (person, tier) in [("alice", "free"), ("alice", "plus"), ("admin", "free")] {
            let reach = PersonalReach::of(person, "bob", tier);
            assert_eq!(reach, PersonalReach::Owner("bob".into()));
            assert!(!reach.all());
            assert!(reach.admits(Some("bob")));
            for owner in [
                None,
                Some(person),
                Some("carol"),
                Some(""),
                Some("Bob"),
                Some("bob "),
            ] {
                assert!(!reach.admits(owner), "{person} {owner:?}");
            }
        }
    }

    #[test]
    fn an_unreadable_owner_reaches_nothing() {
        for tier in ["", "free", "administrator"] {
            let reach = PersonalReach::of("alice", "", tier);
            assert!(!reach.all());
            for owner in [None, Some(""), Some("alice")] {
                assert!(!reach.admits(owner), "{tier} {owner:?}");
            }
        }
        // The person's own id is never compared with an empty owner.
        assert!(!PersonalReach::of("", "", "free").all());
    }
}
