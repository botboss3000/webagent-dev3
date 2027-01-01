//! What the browser reaches for a visitor, somebody without an account (docs/browser-visitors.md).
//! A changed browser can say what it likes, so every request is judged here by its address, from
//! the agent's settings as they are now.
use crate::hop::own_hosts;
use crate::ABILITY;
use webagent_access::browser_choice::on_page;
use webagent_access_host_storage::AccessPolicyStore;
use webagent_app_chat_access as chats;
use webagent_browser::grants;
use webagent_browser::visitors::{Purpose, VisitorSites};
use webagent_chat_host_storage::shared_chat::SharedChatStore;
use webagent_host_core::now;
use webagent_store_host::{store::StoreExt, Store};

/// The most chats one request may name.
const MAX_CHATS: usize = 21;

/// The lists `agent` has for its visitors; nothing while its tools work in another browser, so
/// that only an owner who chose this one gives it to visitors.
pub(crate) async fn listed(store: &Store, agent: &str) -> anyhow::Result<VisitorSites> {
    let settings = store
        .for_agent(agent)
        .await?
        .agent_abilities_for(agent)
        .await?;
    let settings = &settings["settings"][ABILITY];
    if !on_page(settings) {
        return Ok(VisitorSites::default());
    }
    Ok(VisitorSites::new(settings, &own_hosts()))
}

/// Whether `user` may change `agent`'s sites, and so approve one in a chat.
async fn edits(store: &Store, user: &str, agent: &str) -> anyhow::Result<bool> {
    let access = store.live_access(user, agent).await?;
    Ok(access.admitted() && (access.agent_owner_id == user || access.agent_administrator))
}

/// The sites approved in the chats `named` for whoever is in them. A chat counts only when it
/// belongs to `agent` and `user` is in it now; an approval only while the one who gave it may
/// still change the agent's sites.
async fn approved(
    store: &Store,
    user: &str,
    agent: &str,
    named: &[&str],
) -> anyhow::Result<Vec<String>> {
    let mut found = Vec::new();
    for sid in named.iter().filter(|sid| !sid.is_empty()).take(MAX_CHATS) {
        let Some((owner, of_agent, _)) = store.shared_standing(sid, user).await? else {
            continue;
        };
        if of_agent != agent {
            continue;
        }
        let record = store.for_user(&owner).await?;
        if owner != user {
            // Somebody taken out of the chat, or whose chat is no longer shared, is refused here.
            // Asked with the owner's store: with the visitor's own it would not look at the chat.
            let access = chats::live_access(&record, user, sid, agent).await;
            if !access.is_ok_and(|access| access.admitted()) {
                continue;
            }
        }
        for grant in grants::given(record.get(&grants::chat_key(sid)).await?, now()) {
            let giver = grant.by.as_deref().unwrap_or(&owner);
            if !found.contains(&grant.host) && edits(store, giver, agent).await? {
                found.push(grant.host);
            }
        }
    }
    Ok(found)
}

/// The sites of the visitor `user` with `agent` in the chats `named`.
///
/// # Errors
/// When a record cannot be read; callers treat that as a refusal.
pub async fn visitor_sites(
    store: &Store,
    user: &str,
    agent: &str,
    named: &[&str],
) -> anyhow::Result<VisitorSites> {
    let lists = listed(store, agent).await?;
    if !lists.open() || named.is_empty() {
        return Ok(lists);
    }
    let approved = approved(store, user, agent, named).await?;
    Ok(lists.with(approved, &own_hosts()))
}

/// Whether the visitor's browser may ask for `url`.
pub(crate) async fn may_ask(
    store: &Store,
    user: &str,
    agent: &str,
    named: &[&str],
    url: &str,
    purpose: Purpose,
) -> anyhow::Result<bool> {
    let own = own_hosts();
    // Most requests are for a listed address: only the others read the chats.
    let lists = listed(store, agent).await?;
    if !lists.open() || lists.may_ask(url, purpose, &own) {
        return Ok(lists.open());
    }
    let lists = visitor_sites(store, user, agent, named).await?;
    Ok(lists.may_ask(url, purpose, &own))
}
