//! What an outside agent is told when its person has to act first: ordinary text with the link,
//! which works in every client (docs/outside-agents/protocols.md, section 6.1).
use crate::caller::Caller;
use anyhow::{anyhow, Result};
use chrono::DateTime;
use webagent_host_core::now;
use webagent_outside_agents_host::{link_for, Handed, Renew};
use webagent_person_requests::requests::Waiting;

/// The link for request `id`.
async fn handed(from: &Caller, id: &str, renew: Renew) -> Result<Handed> {
    let at = i64::try_from(now())?;
    link_for(&from.app.store, &from.connection.user_id, id, renew, at).await
}

/// The link as the person opens it. The token stands behind `#`, so no server logs it.
fn link(from: &Caller, token: &str, expires_at: i64) -> Result<String> {
    Ok(format!(
        "{}/handover#{token} (works once, until {})",
        from.origin,
        clock(expires_at)?
    ))
}

fn clock(seconds: i64) -> Result<String> {
    let at = DateTime::from_timestamp(seconds, 0).ok_or_else(|| anyhow!("Impossible time"))?;
    Ok(at.format("%Y-%m-%d %H:%M UTC").to_string())
}

/// The text for ask `ask`, which waits for the person's answer to `waiting`; `None` when it does
/// not wait any more.
pub(super) async fn waiting(
    from: &Caller,
    ask: &str,
    waiting: &Waiting,
    renew: Renew,
) -> Result<Option<String>> {
    let need = format!(
        "This needs the person you are working for: {}\n",
        waiting.need
    );
    let then = format!(
        "When they say they are done, call check_request with request_id \"{ask}\". \
         Do not repeat the original call."
    );
    Ok(Some(match handed(from, &waiting.id, renew).await? {
        Handed::Link { token, expires_at } => format!(
            "{need}Give them this link and ask them to open it: {}\nDo not open it yourself. {then}",
            link(from, &token, expires_at)?
        ),
        Handed::Opened { at } => format!(
            "{need}They opened the link at {} and have not finished yet. {then}\nIf they lost the \
             page, call check_request with new_link true.",
            clock(at)?
        ),
        Handed::Full => format!(
            "{need}This request had all the links it may have. They can still answer in the chat \
             in the app; otherwise call cancel_request with request_id \"{ask}\" and ask again."
        ),
        Handed::Settled => return Ok(None),
    }))
}

/// Whether the outside agent was already given a link for request `id`.
pub(super) async fn given(from: &Caller, id: &str) -> Result<bool> {
    Ok(
        sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM handover_links WHERE request_id=?)")
            .bind(id)
            .fetch_one(&from.app.store.app_pool)
            .await?,
    )
}

/// The text when the person pressed Stop; request `id` lets this outside agent go on, which then
/// calls `again` once more.
pub(super) async fn held(from: &Caller, id: &str, again: &str) -> Result<String> {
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
