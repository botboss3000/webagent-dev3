//! What an outside agent is told when its person has to act first: ordinary text with the link,
//! which works in every client (docs/outside-agents/protocols.md, section 6.1).
use crate::caller::Caller;
pub(super) use crate::person::{address, handed, held};
use crate::person::{clock, link};
use anyhow::Result;
use webagent_access::Role;
use webagent_outside_agents_host::{Handed, Renew};
use webagent_person_requests::requests::Waiting;

/// Whether the person signs in to open a link. A visitor's link gives access by itself.
pub(super) fn has_account(from: &Caller) -> bool {
    let identity = from.app.identity.as_ref();
    identity.is_some_and(|identity| identity.principal.role != Role::Guest)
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
