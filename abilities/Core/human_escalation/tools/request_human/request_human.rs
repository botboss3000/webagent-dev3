//! request_human: ask the agent's staff to join this chat.
use super::text;
use crate::{Call, NativeHost};
use anyhow::Result;
use serde::Deserialize;
use serde_json::{json, Value};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct HelpArgs {
    reason: String,
}

pub(super) async fn run(
    host: &dyn NativeHost,
    args: &Value,
    agent: &str,
    actor: &str,
    call: Call<'_>,
) -> Result<Value> {
    if !host.shared_chat_policy(agent).await?.help {
        return Ok(
            json!({"status":"denied","output":"Human handoff is not enabled for this agent; offer to leave staff a message instead"}),
        );
    }
    let help: HelpArgs = webagent_abilities::tool_arguments::read("request_human", args)?;
    text(&help.reason, 300)?;
    let owner = host.shared_chat_owner(call.sid, actor).await?;
    let owner = host.user_store(&owner).await?;
    let asked = host
        .shared_help_request(&owner, call, actor, &help.reason)
        .await?;
    let outcome = asked["outcome"].as_str().unwrap_or_default();
    let output = json!({"outcome":outcome,"help_request":asked["status"],"note":note(outcome)});
    Ok(json!({"status":"success","output":output}))
}

/// What the agent may truthfully tell the user after `outcome` of its request.
fn note(outcome: &str) -> &'static str {
    match outcome {
        "alerted" => "Staff were alerted. Nobody has joined yet. Keep helping meanwhile, and do not promise a time.",
        "waiting_for_user" => "Staff cannot open this chat yet. The user was asked whether staff may join, and nobody is alerted until they agree. Keep helping meanwhile.",
        "joined" => "Staff already joined this chat for an earlier request. Nobody was alerted again.",
        "too_many" => "Staff were not alerted: this chat has asked too many times today. Offer to leave staff a message instead.",
        _ => "Nobody can be reached now, and nobody was alerted. Offer to leave staff a message instead.",
    }
}

#[cfg(test)]
mod tests {
    use super::note;

    #[test]
    fn only_a_sent_alert_is_reported_as_sent() {
        assert!(note("alerted").starts_with("Staff were alerted."));
        for outcome in ["waiting_for_user", "joined", "too_many", "no_staff", ""] {
            assert!(!note(outcome).contains("Staff were alerted"), "{outcome}");
        }
    }
}
