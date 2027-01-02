//! Agent-owned joining policy; app login proves identity, never Operator authority.
//! Two choices (docs/person-limits.md, "Who can use an agent"): Registered (people with an
//! account, who join as Member) and Visitors (anyone; signed-out people chat as Visitor).
use crate::{
    capabilities::membership_level,
    storage::{RecordCodec, Repository},
    Principal, Relationship, Role,
};
use anyhow::Result;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use webagent_accounts::groups::AccountsId;

/// The level a signed-out visitor stands on, below every other one.
const VISITOR: &str = "visitor";

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct MemberAccess {
    /// Whether signed-out visitors may use the agent (Visitors); off (Registered), nobody without
    /// an account does, through any way in. People with an account join as Member either way.
    pub visitor_access: bool,
    /// Whether the app link (/agent/<agent>) is open to visitors; off, they reach
    /// the agent only through its widget sites. It opens nothing while `visitor_access` is off.
    pub share_link: bool,
    pub conversation_privacy: ConversationPrivacy,
    /// The owner's own limit on people active on this agent in the last 30 days, below
    /// their tier's (`OwnerLimits::agent_users`); absent: the tier's.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_users: Option<u32>,
    /// The owner's own limit on people with a run going at once; absent: the tier's.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_users_at_once: Option<u32>,
}
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ConversationPrivacy {
    #[default]
    Private,
    OperatorReviewable,
}

impl<C: RecordCodec> Repository<'_, C> {
    pub async fn member_access(&self, agent: &str) -> Result<MemberAccess> {
        self.for_agent(agent).await?;
        let bytes: Vec<u8> = sqlx::query_scalar("SELECT metadata FROM agents WHERE id=?")
            .bind(agent)
            .fetch_one(self.agent_pool)
            .await?;
        MemberAccess::from_metadata(agent, &self.unseal_agent(&bytes)?)
    }
    /// The membership `user` has of `agent` now, given or automatic; none for a removed account.
    pub async fn resolved_membership(&self, user: &str, agent: &str) -> Result<Option<Value>> {
        let (owner, group) = self.owner_and_group(user, agent).await?;
        let (_, raw, accounts) = self.agent_and_membership(user, agent, &owner).await?;
        if group.is_app()
            && accounts.is_app()
            && (user == owner || given_above_visitor(raw.as_ref())?)
        {
            return membership_from(user, agent, &owner, raw, || {
                unreachable!("owners and people given a level need no account read")
            });
        }
        // The account decides too: it is read before and after the agent's records, as
        // `live_access` does, so the answer was true at one moment.
        let from = self.caller_accounts(group.clone()).await?;
        let mut looks = crate::account_looks::Looks::default();
        let (stored, metadata, raw, accounts) = loop {
            let stored = self.look(&from, user, None, &mut looks).await?;
            let (metadata, raw, accounts) = self.agent_and_membership(user, agent, &owner).await?;
            if self
                .unchanged(&from, &stored, user, None, &mut looks)
                .await?
            {
                break (stored, metadata, raw, accounts);
            }
        };
        let Some(account) = self.caller_state(&from, &stored, user)? else {
            return Ok(None);
        };
        let principal = Principal::from_account(&account)?;
        if !group_admits(&accounts, &group, user == owner, &principal, raw.as_ref())? {
            return Ok(None);
        }
        let policy = MemberAccess::from_metadata(agent, &metadata)?;
        membership_from(user, agent, &owner, raw, || Ok((principal, policy, true)))
    }
}

impl MemberAccess {
    /// Saved limits are whole numbers of at least 1 within the tier fields' bounds.
    pub fn validate(&self) -> Result<()> {
        if self.max_users.is_some_and(|n| n == 0 || n > 1_000_000)
            || self.max_users_at_once.is_some_and(|n| n == 0 || n > 200)
        {
            return Err(anyhow::anyhow!("Invalid agent user limits"));
        }
        Ok(())
    }
    /// `agent`'s joining policy from its metadata record. A record saved before the two choices
    /// may still hold `app_login_members`: it is ignored here and gone at the next save. A
    /// private agent takes no visitors whatever its record says.
    pub fn from_metadata(agent: &str, metadata: &Value) -> Result<Self> {
        let mut stored = metadata["member_access"].clone();
        if stored.is_null() {
            return Ok(Self::default());
        }
        if let Some(fields) = stored.as_object_mut() {
            fields.remove("app_login_members");
        }
        let mut policy: Self = serde_json::from_value(stored)?;
        if private(agent) {
            policy.visitor_access = false;
            policy.share_link = false;
        }
        Ok(policy)
    }
    /// Whether a signed-out visitor may open `agent` in the app itself: the onboarding agent, or
    /// one whose link is shared, where the owner's plan has visitors without a widget
    /// (`plan_allows`).
    pub fn link_open(&self, agent: &str, plan_allows: bool) -> bool {
        self.visitor_access && plan_allows && (agent == "shared_default" || self.share_link)
    }
}

/// Whether an invitation to a chat lets this person in although their access to its agent is
/// revoked. `raw` is their stored membership: none, or one that only recorded that the agent was
/// open to them. Anything else is a decision about the person, which an invitation never undoes.
pub fn invitation_admits(raw: Option<&Value>) -> bool {
    raw.is_none_or(|value| matches!(value["origin"].as_str(), Some("app_login" | "visitor")))
}

/// Whether `agent` is one the app keeps private: the built-in Designer answers only its owner,
/// the people given a level on it and each person's own hidden chats (docs/designer-agent.md); the
/// Build Auditor and the Broker Steward only their owner and the people given a level on them.
pub fn private(agent: &str) -> bool {
    agent == webagent_configuration::designer::AGENT
        || webagent_configuration::built_in::fixed_name(agent).is_some()
}

/// Whether the stored membership `raw` is only what the website chat writes when it lets a guest
/// in. An operator's own choice of Visitor looks the same but for `by_operator`.
pub(crate) fn is_guest_entry(raw: &Value) -> bool {
    raw["relationship"] == "caller"
        && raw["origin"] == "explicit"
        && raw["capability_level_id"] == VISITOR
        && raw["revision"] == 1
        && raw["by_operator"] != true
}

/// Whether the stored membership `raw` was written by a decision about this person, an operator's
/// or their own, not by the automatic access every visit re-reads.
fn decided(raw: &Value) -> bool {
    !["removed", "app_login", "visitor"].contains(&raw["origin"].as_str().unwrap_or("explicit"))
}

/// Whether the stored membership alone settles access: a block, someone who left, or a level
/// above Visitor. A Visitor one also depends on the account and the agent's choice.
fn given_above_visitor(raw: Option<&Value>) -> Result<bool> {
    let Some(raw) = raw.filter(|raw| decided(raw)) else {
        return Ok(false);
    };
    let relationship: Relationship = serde_json::from_value(raw["relationship"].clone())?;
    Ok(relationship == Relationship::Revoked
        || membership_level(Some(raw), relationship)? != VISITOR)
}

/// Whether somebody added this person by name and gave them a level above Visitor. The automatic
/// access of a visit doesn't count, nor does a guest's own row.
fn added_by_name(raw: Option<&Value>) -> Result<bool> {
    let Some(raw) = raw.filter(|raw| decided(raw)) else {
        return Ok(false);
    };
    let relationship: Relationship = serde_json::from_value(raw["relationship"].clone())?;
    Ok(relationship != Relationship::Revoked
        && membership_level(Some(raw), relationship)? != VISITOR)
}

/// The one rule for who may reach an agent at all, by whose accounts the agent uses and where the
/// person's account is. Everything else (status, level, blocks) is asked afterwards.
///
/// An app account reaches an agent with accounts of its own as its owner, as an administrator or
/// when added by name, never as a guest or because it once joined by itself. A client account
/// reaches only the agents of exactly its own group, never as owner or Operator.
pub(crate) fn group_admits(
    agent: &AccountsId,
    caller: &AccountsId,
    owns: bool,
    principal: &Principal,
    raw: Option<&Value>,
) -> Result<bool> {
    if !caller.is_app() {
        return Ok(agent == caller && !owns && !operator(raw));
    }
    Ok(agent.is_app()
        || owns
        || principal.administrator()
        || (principal.role != Role::Guest && added_by_name(raw)?))
}

/// Whether the stored membership `raw` names an Operator or an owner.
fn operator(raw: Option<&Value>) -> bool {
    raw.is_some_and(|raw| raw["agent_administrator"] == true || raw["relationship"] == "owner")
}

/// Whether a person of `target`'s group may be given access to an agent that uses the accounts of
/// `agent`: somebody of the same group, or an app account that is no guest. Operators are app
/// accounts.
pub(crate) fn may_be_given(
    agent: &AccountsId,
    target: &AccountsId,
    role: Role,
    operator: bool,
) -> bool {
    if target.is_app() {
        agent.is_app() || role != Role::Guest
    } else {
        agent == target && !operator
    }
}

/// `resolved_membership` from records already read: `raw` is the stored membership and
/// `fallback` supplies the account, the joining policy and whether the owner's plan has visitors
/// without a widget, asked for only when the owner or a given level does not decide.
pub(crate) fn membership_from(
    user: &str,
    agent: &str,
    owner: &str,
    raw: Option<Value>,
    fallback: impl FnOnce() -> Result<(Principal, MemberAccess, bool)>,
) -> Result<Option<Value>> {
    let revision = raw
        .as_ref()
        .and_then(|v| v["revision"].as_u64())
        .unwrap_or(1);
    if user == owner {
        return Ok(Some(
            json!({"user_id":user,"agent_id":agent,"relationship":"owner","capability_level_id":"operator","revision":revision,"origin":"owner"}),
        ));
    }
    if given_above_visitor(raw.as_ref())? {
        return Ok(raw);
    }
    let (principal, policy, plan_allows) = fallback()?;
    let guest = principal.role == Role::Guest;
    if guest && !policy.visitor_access {
        // Registered: a guest admitted earlier (a widget's stored Caller) is refused like a new
        // one. The stored row stays, so choosing Visitors again lets them back in.
        return Ok(None);
    }
    if raw.as_ref().is_some_and(decided) {
        return Ok(raw);
    }
    let (level, relationship, origin) = if !guest && !private(agent) {
        ("member", Relationship::Member, "app_login")
    } else if guest && policy.link_open(agent, plan_allows) {
        // Widget guests carry their own Caller membership and never reach here.
        (VISITOR, Relationship::Caller, "visitor")
    } else {
        return Ok(None);
    };
    Ok(Some(
        json!({"user_id":user,"agent_id":agent,"relationship":relationship,"capability_level_id":level,"revision":revision,"origin":origin}),
    ))
}

#[cfg(test)]
mod two_choices_tests {
    use super::*;
    use crate::AccountStatus;
    use webagent_configuration::designer::AGENT as DESIGNER;

    fn person(role: Role) -> Principal {
        Principal {
            user_id: "u1".into(),
            status: AccountStatus::Active,
            role,
            tier_id: "anonymous".into(),
            access_revision: 1,
            test_account: false,
        }
    }
    /// The level somebody with `role` and the stored membership `raw` has, by the plan's say on
    /// visitors without a widget.
    fn level_of(
        agent: &str,
        role: Role,
        policy: &MemberAccess,
        raw: Option<Value>,
        plan_allows: bool,
    ) -> Option<String> {
        let read = || Ok((person(role), policy.clone(), plan_allows));
        membership_from("u1", agent, "owner", raw, read)
            .unwrap()
            .filter(|value| value["relationship"] != "revoked")
            .map(|value| {
                value["capability_level_id"]
                    .as_str()
                    .unwrap_or("visitor")
                    .to_owned()
            })
    }
    fn level(agent: &str, role: Role, policy: &MemberAccess) -> Option<String> {
        level_of(agent, role, policy, None, true)
    }
    fn registered() -> MemberAccess {
        MemberAccess {
            share_link: true,
            ..Default::default()
        }
    }
    fn visitors() -> MemberAccess {
        MemberAccess {
            visitor_access: true,
            ..registered()
        }
    }
    fn stored(relationship: &str, level: Option<&str>, origin: &str) -> Option<Value> {
        let mut value = json!({"user_id":"u1","agent_id":"agent-a","revision":4,
            "relationship":relationship,"origin":origin});
        if let Some(level) = level {
            value["capability_level_id"] = json!(level);
        }
        Some(value)
    }

    #[test]
    fn people_with_an_account_join_as_member_under_both_choices() {
        for policy in [registered(), visitors()] {
            assert_eq!(
                level("agent-a", Role::User, &policy).as_deref(),
                Some("member")
            );
        }
    }

    #[test]
    fn guests_reach_only_the_onboarding_agent_or_a_shared_link_and_only_under_visitors() {
        let unshared = MemberAccess {
            share_link: false,
            ..visitors()
        };
        assert_eq!(
            level("shared_default", Role::Guest, &unshared).as_deref(),
            Some("visitor")
        );
        assert_eq!(level("agent-a", Role::Guest, &unshared), None);
        assert_eq!(
            level("agent-a", Role::Guest, &visitors()).as_deref(),
            Some("visitor")
        );
        // Registered: a shared link admits nobody without an account.
        assert_eq!(level("agent-a", Role::Guest, &registered()), None);
        assert_eq!(level("shared_default", Role::Guest, &registered()), None);
    }

    #[test]
    fn a_plan_with_widgets_only_closes_the_link_and_keeps_widget_guests() {
        let caller = || stored("caller", None, "explicit");
        assert_eq!(
            level_of("agent-a", Role::Guest, &visitors(), None, false),
            None
        );
        assert_eq!(
            level_of("agent-a", Role::Guest, &visitors(), caller(), false).as_deref(),
            Some("visitor")
        );
    }

    #[test]
    fn an_invitation_undoes_only_a_lapsed_open_door() {
        assert!(invitation_admits(None));
        for (origin, admits) in [
            (json!("app_login"), true),
            (json!("visitor"), true),
            (json!("removed"), false),
            (json!("left"), false),
            (json!("blocked"), false),
            (json!("explicit"), false),
            (json!("unknown"), false),
            (Value::Null, false),
            (json!(1), false),
        ] {
            let raw = json!({"relationship":"revoked","origin":origin});
            assert_eq!(invitation_admits(Some(&raw)), admits, "{origin}");
        }
        assert!(!invitation_admits(Some(&json!({"relationship":"revoked"}))));
    }

    #[test]
    fn an_earlier_guest_is_refused_under_registered_and_back_under_visitors() {
        for (kept, origin) in [
            (None, "explicit"),
            (Some("visitor"), "explicit"),
            (Some("visitor"), "visitor"),
        ] {
            let raw = || stored("caller", kept, origin);
            assert_eq!(
                level_of("agent-a", Role::Guest, &registered(), raw(), true),
                None
            );
            assert_eq!(
                level_of("agent-a", Role::Guest, &visitors(), raw(), true).as_deref(),
                Some("visitor")
            );
        }
    }

    #[test]
    fn raised_guests_and_accounts_at_any_level_keep_access_and_blocks_hold() {
        for policy in [registered(), visitors()] {
            let raised = stored("member", Some("level_vip"), "explicit");
            assert_eq!(
                level_of("agent-a", Role::Guest, &policy, raised, true).as_deref(),
                Some("level_vip")
            );
            // A person with an account an operator put on Visitor stays there.
            let lowered = stored("caller", Some("visitor"), "explicit");
            assert_eq!(
                level_of("agent-a", Role::User, &policy, lowered, true).as_deref(),
                Some("visitor")
            );
            for role in [Role::Guest, Role::User] {
                for origin in ["blocked", "left"] {
                    let gone = stored("revoked", None, origin);
                    assert_eq!(level_of("agent-a", role, &policy, gone, true), None);
                }
            }
        }
    }

    #[test]
    fn the_built_in_designer_admits_only_people_given_a_level() {
        // Whatever its record says, an old or a tampered one included.
        let record = json!({"member_access":{"visitor_access":true,"share_link":true,"app_login_members":true}});
        let policy = MemberAccess::from_metadata(DESIGNER, &record).unwrap();
        assert!(!policy.visitor_access && !policy.share_link);
        let caller = || stored("caller", None, "explicit");
        assert_eq!(level(DESIGNER, Role::User, &policy), None);
        assert_eq!(level(DESIGNER, Role::Guest, &policy), None);
        assert_eq!(
            level_of(DESIGNER, Role::Guest, &policy, caller(), true),
            None
        );
        let added = stored("member", Some("member"), "explicit");
        assert_eq!(
            level_of(DESIGNER, Role::User, &policy, added, true).as_deref(),
            Some("member")
        );
        // The same record opens any other agent.
        let other = MemberAccess::from_metadata("agent-a", &record).unwrap();
        assert_eq!(
            level("agent-a", Role::Guest, &other).as_deref(),
            Some("visitor")
        );
    }

    #[test]
    fn an_old_record_loads_without_its_login_switch_and_saves_without_it() {
        for old in [true, false] {
            let record = json!({"member_access":{"visitor_access":false,"app_login_members":old,
                "conversation_privacy":"operator_reviewable"}});
            let policy = MemberAccess::from_metadata("agent-a", &record).unwrap();
            assert_eq!(
                level("agent-a", Role::User, &policy).as_deref(),
                Some("member")
            );
            assert_eq!(level("agent-a", Role::Guest, &policy), None);
            let saved = serde_json::to_value(&policy).unwrap();
            assert!(saved.get("app_login_members").is_none());
            assert_eq!(saved["conversation_privacy"], "operator_reviewable");
        }
        // Only that one field is forgiven, and a save that sends it is refused.
        let other = json!({"member_access":{"unknown":true}});
        assert!(MemberAccess::from_metadata("agent-a", &other).is_err());
        assert!(serde_json::from_value::<MemberAccess>(json!({"app_login_members":true})).is_err());
    }
}
