//! What every protocol tells an outside agent whose person has to act: the link
//! (docs/outside-agents/handover.md, section 7), and that the person pressed Stop.
use crate::caller::Caller;
use anyhow::{anyhow, Result};
use chrono::DateTime;
use webagent_host_core::now;
use webagent_outside_agents_host::{link_for, Handed, Renew};

/// The link for request `id`.
pub(crate) async fn handed(from: &Caller, id: &str, renew: Renew) -> Result<Handed> {
    let at = i64::try_from(now())?;
    link_for(&from.app.store, &from.connection.user_id, id, renew, at).await
}

/// The address the person opens. The token stands behind `#`, so no server logs it.
pub(crate) fn address(from: &Caller, token: &str) -> String {
    format!("{}/handover#{token}", from.origin)
}

/// The link with what the person has to know about it.
pub(crate) fn link(from: &Caller, token: &str, expires_at: i64) -> Result<String> {
    Ok(format!(
        "{} (works once, until {})",
        address(from, token),
        clock(expires_at)?
    ))
}

pub(crate) fn clock(seconds: i64) -> Result<String> {
    let at = DateTime::from_timestamp(seconds, 0).ok_or_else(|| anyhow!("Impossible time"))?;
    Ok(at.format("%Y-%m-%d %H:%M UTC").to_string())
}

/// The text when the person pressed Stop; request `id` lets this outside agent go on, which then
/// calls `again` once more.
pub(crate) async fn held(from: &Caller, id: &str, again: &str) -> Result<String> {
    // The caller has nothing to ask a new link with, so a lost page gets one by itself.
    Ok(match handed(from, id, Renew::Lost).await? {
        Handed::Link { token, expires_at } => format!(
            "The person stopped this. Ask them. If they want you to go on, give them this link: \
             {}\nDo not open it yourself. When they say you may go on, call {again} again.",
            link(from, &token, expires_at)?
        ),
        Handed::Opened { .. } => format!(
            "The person stopped this and opened your link, but has not let you go on yet. When \
             they say you may, call {again} again."
        ),
        Handed::Full => "The person stopped this. Only they can let you go on, in the chat in \
             the app."
            .to_owned(),
        Handed::Settled => {
            format!("The person just changed whether you may go on. Call {again} again.")
        }
    })
}
