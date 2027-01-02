//! Shared conversation access keeps actor and storage-owner identities separate (root split T3.1:
//! moved out of the root package; the root names it `shared_chat`).
use anyhow::{anyhow, bail, Result};
use serde_json::Value;
use std::collections::{BTreeSet, HashSet};
use std::time::Duration;
use tokio_util::sync::CancellationToken;
use webagent_access::chat_people::{self, HistoryFrom};
use webagent_access_host_storage::AccessPolicyStore;
use webagent_access_host_storage::AccessRepositoryStore;
use webagent_accounts_host::group_accounts::GroupAccounts;
use webagent_accounts_host::AccountsStore;
use webagent_app_state::App;
/// Resolved conversation binding (with its Engine `SessionBinding` impl) in the app-state crate.
pub use webagent_app_state::SessionAccess;
use webagent_chat::help::{self, HelpRequest};
pub use webagent_chat::shared::{AccessKind, SessionAuthorityDenied, SharedChatPolicy};
use webagent_chat_host_storage::shared_chat::settings;
use webagent_chat_host_storage::SharedChatStore;
/// Which runs are an outside agent's, and which of them have no model.
pub use webagent_engine::runtime::outside;
use webagent_host_core::key;
use webagent_store_host::participation::ParticipationStoreExt;
use webagent_store_host::Store;
/// The agent a session belongs to: the Engine's `session_agent_id`, read through the chat port
/// without building the engine.
pub async fn session_agent_id(app: &App, sid: &str) -> Result<String> {
    use webagent_engine::runtime::ports::ChatAuthority;
    EngineChat.agent_id(&app.store, sid).await
}
/// The record of an active chat. Asked several times at every model step: a kept one is not
/// copied (#503).
pub async fn active_session(store: &Store, sid: &str) -> Result<std::sync::Arc<Value>> {
    let session = webagent_host_core::StoreCore::get_shared(store, &key("session", sid))
        .await?
        // An erased session answers as an archived one does (404 "Session not found"), so a page
        // holding its id starts a new one (the Designer's Ask tab after its 24-hour erase).
        .ok_or(webagent_store_host::session::ArchivedSession)?;
    if session["status"] != "active" {
        return Err(webagent_store_host::session::ArchivedSession.into());
    }
    Ok(session)
}
pub fn actor(app: &App) -> &str {
    app.chat_actor
        .as_deref()
        .unwrap_or(app.store.current_user_id())
}
pub async fn policy(store: &Store, agent: &str) -> Result<SharedChatPolicy> {
    webagent_storage_host::session_migrations::shared_chat_policy(store, agent).await
}
pub async fn staff(store: &Store, user: &str, agent: &str) -> Result<bool> {
    Ok(store.agent_authority(user, agent).await?["can_manage"] == true)
}
/// Whether staff may be in chat `sid` now, from its record `session` and, for a private chat, from
/// its request for help read here (`owner_store` is the chat owner's store).
pub async fn open_to_staff(owner_store: &Store, sid: &str, session: &Value) -> Result<bool> {
    let help = if session["conversation_privacy"] == "operator_reviewable" {
        None
    } else {
        owner_store
            .get(&key("shared_help", sid))
            .await?
            .as_ref()
            .and_then(HelpRequest::read)
    };
    Ok(help::open_to_staff(
        session,
        help.as_ref(),
        settings().help_open_days,
        webagent_host_core::now(),
    ))
}
/// How `user` is in a chat of `agent` that somebody else owns, `None` when not at all: staff who
/// joined it while they are staff and the chat is open to staff, or somebody who joined it
/// (`joined`) while the agent allows sharing chats. Staff who joined are only ever in it as staff:
/// their mark shows them the whole chat, so without their right nothing is left.
async fn place_in_chat(
    owner_store: &Store,
    session: &Value,
    sid: &str,
    user: &str,
    agent: &str,
    joined: bool,
) -> Result<Option<AccessKind>> {
    if session["operator_joined"][user] == true {
        let staff = staff(owner_store, user, agent).await?
            && open_to_staff(owner_store, sid, session).await?;
        return Ok(staff.then_some(AccessKind::Staff));
    }
    let joined = joined && policy(owner_store, agent).await?.shareable;
    Ok(joined.then_some(AccessKind::Participant))
}
pub async fn resolve(app: &App, sid: &str, user: &str) -> Result<SessionAccess> {
    resolve_internal(app, sid, user, false, false).await
}
/// Resolves an owned session for a lifecycle action (archive or un-archive), including an
/// archived one.
pub async fn resolve_lifecycle(app: &App, sid: &str, user: &str) -> Result<SessionAccess> {
    resolve_internal(app, sid, user, true, false).await
}
async fn resolve_internal(
    app: &App,
    sid: &str,
    user: &str,
    lifecycle: bool,
    deleted_receipt: bool,
) -> Result<SessionAccess> {
    resolve_store_internal(
        &app.store,
        sid,
        user,
        app.identity.as_deref(),
        lifecycle,
        deleted_receipt,
    )
    .await
}
pub async fn scope(app: App, sid: &str) -> Result<App> {
    let actor = actor(&app).to_owned();
    let access = resolve(&app, sid, &actor).await?;
    let mut scoped = app.clone();
    scoped.store = app
        .store
        .for_user(&access.owner_id)
        .await?
        .for_agent(&access.agent_id)
        .await?;
    scoped.chat_actor = Some(actor);
    scoped.chat_access = Some(access);
    Ok(scoped)
}

pub async fn live_access(
    store: &Store,
    user: &str,
    sid: &str,
    agent: &str,
) -> Result<webagent_access::authority::LiveAccess> {
    let mut access = match designer_chat(store, user, sid, agent).await? {
        DesignerChat::Not => store.live_access(user, agent).await?,
        DesignerChat::Own => store.designer_member_access(user, agent).await?,
    };
    // A blocked access (#432: the agent's owner is suspended or gone) stays refused: being a
    // participant of the chat never reopens it. The owner's own access takes no extra read.
    if access.blocked.is_none()
        && !sid.is_empty()
        && (user != store.current_user_id()
            || access.relationship == webagent_access::Relationship::Revoked)
    {
        let standing = store.shared_standing(sid, user).await?;
        // Nobody knows whose chat this is, so nothing that changes anything runs unasked.
        access.staff_in_chat = standing.is_none();
        if let Some((owner, chat_agent, joined)) = standing {
            if owner != user {
                if chat_agent != agent {
                    bail!("Session agent conflict");
                }
                let owner_store = store.for_user(&owner).await?;
                let session =
                    webagent_host_core::StoreCore::get_shared(&owner_store, &key("session", sid))
                        .await?;
                let place = match session.as_deref() {
                    Some(session) => {
                        place_in_chat(&owner_store, session, sid, user, agent, joined).await?
                    }
                    None => None,
                };
                access.staff_in_chat = place == Some(AccessKind::Staff);
                in_someone_elses_chat(store, user, agent, place, &mut access).await?;
                let whole = session.is_some_and(|session| {
                    chat_people::history_from(&session, user) == HistoryFrom::Whole
                });
                access.not_here = if joined && !whole {
                    webagent_access::authority::NOT_FROM_JOINING
                } else {
                    webagent_access::authority::NOT_FOR_JOINED
                };
            }
        }
    }
    if !sid.is_empty() {
        // The kept copy the run's other reads use (#503): asked at every tool decision.
        let session =
            webagent_host_core::StoreCore::get_shared(store, &key("session", sid)).await?;
        // Not a chat of this person's own store: it may be somebody else's.
        if session.is_none() && user == store.current_user_id() {
            access.staff_in_chat = true;
        }
        // Only the designer route writes the mark, and every session update keeps it as it was
        // (crates/modules/chat/src/session.rs), so no person, fork or mode change sets or drops it.
        if session.is_some_and(|session| session["designer_hidden"] == true) {
            access.only_tools = Some(webagent_access::authority::DESIGNER_RUN_TOOLS);
        }
    }
    Ok(access)
}

/// Whether joining a shared chat of `agent` may let somebody with `role` in: a person with an
/// account always, a guest only where the agent takes visitors (docs/person-limits.md).
pub async fn guest_welcome(
    store: &Store,
    role: webagent_access::Role,
    agent: &str,
) -> Result<bool> {
    if role != webagent_access::Role::Guest {
        return Ok(true);
    }
    let view = store.for_agent(agent).await?;
    Ok(view
        .access_repository()
        .member_access(agent)
        .await?
        .visitor_access)
}

/// `access` of `user` to a chat owned by someone else, by their `place` in it ([`place_in_chat`]);
/// a guest without a level of their own needs an agent that takes visitors too. Anyone without a
/// place, staff who did not join, a removed person or one whose agent stopped sharing included, is
/// refused, whatever they may do with the agent itself, so their run stops at its next check in
/// any process.
async fn in_someone_elses_chat(
    store: &Store,
    user: &str,
    agent: &str,
    place: Option<AccessKind>,
    access: &mut webagent_access::authority::LiveAccess,
) -> Result<()> {
    if place == Some(AccessKind::Participant) {
        if access.relationship == webagent_access::Relationship::Revoked
            && webagent_access::membership::invitation_admits(
                store.agent_membership(user, agent).await?.as_ref(),
            )
            && guest_welcome(store, access.principal.role, agent).await?
        {
            access.relationship = webagent_access::Relationship::Caller;
            // A participant let in this way is not refused (#440): drop the refusal read before.
            if access.admitted() {
                access.refusal = None;
            }
        }
    } else if place.is_none() {
        access.relationship = webagent_access::Relationship::Revoked;
        access.refusal = Some(webagent_access::authority::Refusal::AccessLost);
    }
    Ok(())
}

/// What chat `sid` is to the built-in Designer `agent` for `user`.
#[derive(Debug, PartialEq, Eq)]
enum DesignerChat {
    /// Ordinary access: not a hidden chat of the built-in Designer, someone else's, or the
    /// Designer is off.
    Not,
    /// `user`'s own hidden Designer chat while the Designer is on: let in at its Member level.
    Own,
}

/// Read from the records at each decision, never from the run: the chat is hidden, it is a chat of the
/// built-in Designer, `user` owns it, and the Designer is on now. Someone else's hidden chat gets
/// ordinary access, which a person the Designer does not admit never has. Keep in step with
/// `StorageStore::slot_access` (storage/host/src/requester_quota.rs), which counts run slots so.
async fn designer_chat(store: &Store, user: &str, sid: &str, agent: &str) -> Result<DesignerChat> {
    use webagent_configuration::designer;
    if agent != designer::AGENT || !hidden_designer(store, sid).await? {
        return Ok(DesignerChat::Not);
    }
    let directory = store
        .shared_directory(sid)
        .await?
        .ok_or_else(|| anyhow!("Session not found"))?;
    Ok(designer_chat_kind(
        designer::enabled(),
        directory["agent_id"] == agent && directory["owner_id"] == user,
    ))
}

/// [`designer_chat`] for a hidden chat of the built-in Designer: only the chat's owner, and only
/// while the Designer is on, is let in at its Member level. Otherwise the chat gets plain access,
/// which refuses anyone not a member of the Designer as an ordinary refusal, never an error, so a
/// run, its recovery and the erase pass still settle after the switch goes off.
fn designer_chat_kind(enabled: bool, own: bool) -> DesignerChat {
    if enabled && own {
        DesignerChat::Own
    } else {
        DesignerChat::Not
    }
}

/// Whether `sid` is a hidden Chat designer session, by its own record.
pub async fn hidden_designer(store: &Store, sid: &str) -> Result<bool> {
    if sid.is_empty() {
        return Ok(false);
    }
    // The kept copy the run's other reads use (#503): asked at every tool decision.
    Ok(
        webagent_host_core::StoreCore::get_shared(store, &key("session", sid))
            .await?
            .is_some_and(|session| session["designer_hidden"] == true),
    )
}

/// Whether the outside agent that started `run` (`run.outside`) may still have it done, read
/// live from its connection and the chat (docs/outside-agents.md). The person's access to the
/// agent of `run` is the caller's to check.
pub async fn outside_allowed(store: &Store, run: &Value) -> Result<bool> {
    let user = run["requester_user_id"]
        .as_str()
        .unwrap_or(store.current_user_id());
    let session = match run["session_id"].as_str() {
        Some(sid) => store.get(&key("session", sid)).await?.unwrap_or_default(),
        None => Value::Null,
    };
    let now = i64::try_from(webagent_host_core::now())?;
    webagent_outside_agents_host_storage::allowed(&store.0, user, run, &session, now).await
}

/// The controls this chat's reader holds. Without an access record the caller is not a person's
/// request to a chat (the loop, a handler called directly), as for the chat's access guard.
pub async fn held(app: &App) -> Result<webagent_chat::controls::Held> {
    let Some(access) = app.chat_access.as_ref() else {
        return Ok(webagent_chat::controls::Held::everything());
    };
    let chat = webagent_chat_host_storage::chat_config::chat(&app.store, &access.agent_id).await?;
    Ok(chat.held(&access.viewer))
}

pub async fn scope_lifecycle(app: App, sid: &str) -> Result<App> {
    scope_lifecycle_receipt(app, sid, false).await
}
// A deleted owner's tombstone is accessible solely for an idempotent delete receipt.
pub async fn scope_delete(app: App, sid: &str) -> Result<App> {
    scope_lifecycle_receipt(app, sid, true).await
}
async fn scope_lifecycle_receipt(app: App, sid: &str, deleted_receipt: bool) -> Result<App> {
    let actor = actor(&app).to_owned();
    let access = resolve_internal(&app, sid, &actor, true, deleted_receipt).await?;
    if !access.is_owner() {
        bail!("Owner access required");
    }
    let mut scoped = app.clone();
    scoped.store = app
        .store
        .for_user(&access.owner_id)
        .await?
        .for_agent(&access.agent_id)
        .await?;
    scoped.chat_actor = Some(actor);
    scoped.chat_access = Some(access);
    Ok(scoped)
}

// Shared conversations retain each incoming message as a separate requester-bound follow-up:
// when someone other than the owner can still write here. An owner alone reads no sharing policy.
pub async fn uses_shared_queue(app: &App, sid: &str) -> Result<bool> {
    if actor(app) != app.store.current_user_id() {
        return Ok(true);
    }
    let session = app
        .store
        .get(&format!("session:{sid}"))
        .await?
        .ok_or_else(|| anyhow::anyhow!("Session not found"))?;
    if session["operator_joined"]
        .as_object()
        .is_some_and(|staff| !staff.is_empty())
    {
        return Ok(true);
    }
    if !app
        .store
        .shared_participants(sid)
        .await?
        .iter()
        .any(|member| member["user_id"] != app.store.current_user_id())
    {
        return Ok(false);
    }
    let agent = session["agent_id"].as_str().unwrap_or("shared_default");
    Ok(policy(&app.store, agent).await?.shareable)
}

/// `caller` is the request's identity. When it is `user` and its account's `auth_epoch` and
/// sign-in record are unchanged (one indexed read, also on a long-lived stream's later checks),
/// the account is as it was when the identity was checked active and approved; otherwise the
/// account record is read and checked here.
async fn resolve_store_internal(
    store: &Store,
    sid: &str,
    user: &str,
    caller: Option<&webagent_access::identity::Identity>,
    lifecycle: bool,
    deleted_receipt: bool,
) -> Result<SessionAccess> {
    let unchanged = match caller.filter(|identity| identity.user_id() == user) {
        Some(identity) if identity.auth_epoch.is_some() => {
            GroupAccounts::of_user(store, user)
                .await?
                .repository()
                .sign_in_epoch(user, &identity.credential_key, &identity.credential_record)
                .await?
                == identity.auth_epoch
        }
        _ => false,
    };
    if !unchanged {
        let account = store
            .account_by_id(user)
            .await?
            .ok_or_else(|| anyhow!("Account not found"))?;
        if !webagent_access::Principal::from_account(&account)?.active()
            || account["is_approved"] != true
        {
            bail!("Account unavailable");
        }
    }
    let mut directory = store.shared_directory(sid).await?;
    if directory.is_none() {
        let owner = store.for_user(user).await?;
        if let Some(session) = owner.get(&format!("session:{sid}")).await? {
            store
                .register_shared_session(
                    user,
                    sid,
                    session["agent_id"].as_str().unwrap_or("shared_default"),
                )
                .await?;
            directory = store.shared_directory(sid).await?;
        }
    }
    let directory = directory.ok_or_else(|| anyhow!("Session not found"))?;
    let owner = directory["owner_id"]
        .as_str()
        .ok_or_else(|| anyhow!("Invalid directory"))?;
    let agent = directory["agent_id"]
        .as_str()
        .ok_or_else(|| anyhow!("Invalid directory"))?;
    let storage = store.for_user(owner).await?;
    let pinned = storage
        .get(&format!("session:{sid}"))
        .await?
        .ok_or_else(|| anyhow!("Session not found"))?;
    let kind = if owner == user {
        AccessKind::Owner
    } else {
        let joined = store.shared_is_participant(sid, user).await?;
        place_in_chat(&storage, &pinned, sid, user, agent, joined)
            .await?
            .ok_or_else(|| anyhow!("Session not found"))?
    };
    let live = live_access(&store, user, sid, agent).await?;
    if !live.admitted() {
        return Err(SessionAuthorityDenied.into());
    }
    // The session record read above, in this same call, decides its status too.
    let session = pinned;
    if (session["status"] == "deleted" && !deleted_receipt)
        || (!lifecycle && session["status"] != "active")
    {
        bail!("Session unavailable");
    }
    if lifecycle && kind != AccessKind::Owner {
        bail!("Owner access required");
    }
    Ok(SessionAccess {
        actor_id: user.into(),
        owner_id: owner.into(),
        session_id: sid.into(),
        agent_id: agent.into(),
        viewer: webagent_chat::controls::Viewer::of(&live),
        history: match kind {
            // Only somebody who joined can be limited to a part of the chat.
            AccessKind::Participant => chat_people::history_from(&session, user),
            AccessKind::Owner | AccessKind::Staff => HistoryFrom::Whole,
        },
        kind,
    })
}
/// The access of a reader who sees only a part of the chat; `None` for everybody else.
fn limited(app: &App) -> Option<&SessionAccess> {
    app.chat_access
        .as_ref()
        .filter(|access| access.history != HistoryFrom::Whole)
}
/// Whether this reader sees only a part of the chat (docs/shared-conversations.md).
pub fn sees_part(app: &App) -> bool {
    limited(app).is_some()
}
/// The first message sequence of this reader's part of the chat; 0 for the whole chat.
pub fn earliest(app: &App) -> i64 {
    match limited(app).map(|access| access.history) {
        None | Some(HistoryFrom::Whole) => 0,
        Some(HistoryFrom::From { seq, .. }) => seq,
        Some(HistoryFrom::Nothing) => i64::MAX,
    }
}
/// When this reader's part of the chat begins, in seconds; 0 for the whole chat.
pub fn part_since(app: &App) -> u64 {
    match limited(app).map(|access| access.history) {
        None | Some(HistoryFrom::Whole) => 0,
        Some(HistoryFrom::From { at, .. }) => at,
        Some(HistoryFrom::Nothing) => u64::MAX,
    }
}
/// Which of `runs` this reader sees; `None` when they see the whole chat (nothing is read then).
/// A run counts by its own message; one without a message by when it was made. A run that cannot
/// be found is hidden.
pub async fn seen_runs(app: &App, runs: &[&str]) -> Result<Option<HashSet<String>>> {
    let Some(access) = limited(app) else {
        return Ok(None);
    };
    let HistoryFrom::From { seq, at } = access.history else {
        return Ok(Some(HashSet::new()));
    };
    let sid = access.session_id.as_str();
    let runs: BTreeSet<&str> = runs.iter().copied().filter(|id| !id.is_empty()).collect();
    if runs.is_empty() {
        return Ok(Some(HashSet::new()));
    }
    let runs: Vec<&str> = runs.into_iter().collect();
    let messages = app.store.first_message_seqs(sid, &runs).await?;
    let mut seen = HashSet::new();
    for run in runs {
        let visible = match messages.get(run) {
            Some(first) => *first >= seq,
            None => app
                .store
                .get(&format!("run_view:{run}"))
                .await?
                .is_some_and(|view| {
                    view["session_id"] == sid
                        && view["created_at"].as_u64().is_some_and(|made| made >= at)
                }),
        };
        if visible {
            seen.insert(run.to_owned());
        }
    }
    Ok(Some(seen))
}
/// Whether this reader's part of the chat has run `run`.
pub async fn sees_run(app: &App, run: &str) -> Result<bool> {
    Ok(seen_runs(app, &[run])
        .await?
        .is_none_or(|seen| seen.contains(run)))
}
/// Leaves in `rows` only those whose run (`field` names it) this reader sees. A row that names no
/// run is left out for somebody who sees a part of the chat.
pub async fn retain_seen(app: &App, rows: &mut Vec<Value>, field: &str) -> Result<()> {
    let runs: Vec<&str> = rows.iter().filter_map(|row| row[field].as_str()).collect();
    if let Some(seen) = seen_runs(app, &runs).await? {
        rows.retain(|row| row[field].as_str().is_some_and(|run| seen.contains(run)));
    }
    Ok(())
}
/// The name a chat's owner is shown with.
pub async fn owner_name(store: &Store, owner: &str) -> Result<String> {
    let profile = store.user_profile(owner).await?.unwrap_or_default();
    let name = profile["display_name"].as_str().unwrap_or("").trim();
    Ok(if name.is_empty() {
        "the chat owner"
    } else {
        name
    }
    .to_owned())
}
/// The chat's name for somebody who sees only a part of it (`access`), since its title may tell
/// the rest; `None` for everybody else.
pub async fn replaced_title(store: &Store, access: &SessionAccess) -> Result<Option<String>> {
    if access.history == HistoryFrom::Whole {
        return Ok(None);
    }
    let name = owner_name(store, &access.owner_id).await?;
    Ok(Some(format!("Chat with {name}")))
}
/// The chat's row (`session_read_summary`) as this reader sees it: for somebody who sees only a
/// part of the chat, without its title and without the note and flag of a run they do not see.
pub async fn session_row(app: &App, sid: &str) -> Result<Value> {
    use webagent_store_host::session::ChatSessionStoreExt;
    let mut row = app.store.session_read_summary(sid).await?;
    let Some(access) = limited(app) else {
        return Ok(row);
    };
    if let Some(title) = replaced_title(&app.store, access).await? {
        row["title"] = Value::String(title);
    }
    if !sees_run(app, row["flag_run_id"].as_str().unwrap_or("")).await? {
        for field in [
            "flag",
            "flag_source",
            "notification",
            "flag_run_id",
            "flag_set_at",
        ] {
            row[field] = Value::Null;
        }
        row["notification_pending"] = Value::Bool(false);
    }
    Ok(row)
}
/// Whether an error of [`resolve_store`] is a refusal (no such chat or account, or no access)
/// rather than a failure to read (a busy database), which callers may try again.
pub fn is_refusal(error: &anyhow::Error) -> bool {
    error.is::<SessionAuthorityDenied>() || REFUSALS.contains(&error.to_string().as_str())
}

/// The texts [`resolve_store`] refuses with.
const REFUSALS: [&str; 7] = [
    "Account not found",
    "Account unavailable",
    "Session not found",
    "Invalid directory",
    "Session unavailable",
    "Owner access required",
    "Session agent conflict",
];

pub async fn resolve_store(store: &Store, sid: &str, user: &str) -> Result<SessionAccess> {
    resolve_store_internal(store, sid, user, None, false, false).await
}

pub async fn guard_operation<T>(
    store: &Store,
    sid: &str,
    cancel: CancellationToken,
    operation: impl std::future::Future<Output = Result<T>>,
) -> Result<T> {
    let initial = store
        .get(&key("session", sid))
        .await?
        .filter(|session| session["status"] == "active")
        .ok_or_else(|| anyhow::Error::from(webagent_store_host::session::ArchivedSession))?;
    let epoch = initial["execution_epoch"].as_u64().unwrap_or(0);
    // A failed read (for example a busy pool) proves nothing about the session;
    // only a read that shows it gone, inactive or re-epoched stops the operation.
    tokio::pin!(operation);
    let mut poll = tokio::time::interval(Duration::from_millis(100));
    loop {
        tokio::select! {
            result=&mut operation=>{
                let available=still_available(store.get(&key("session",sid)).await,epoch);
                if !available {cancel.cancel();return Err(webagent_store_host::session::ArchivedSession.into());}
                return result;
            },
            _=poll.tick()=>{
                let available=still_available(store.get(&key("session",sid)).await,epoch);
                if !available {
                    cancel.cancel();
                    // Poll cancellation cleanup before dropping a worker socket.
                    let _=tokio::time::timeout(Duration::from_secs(5),&mut operation).await;
                    return Err(webagent_store_host::session::ArchivedSession.into());
                }
            }
        }
    }
}

// A failed read (for example a busy pool) proves nothing about the session.
fn still_available(read: Result<Option<Value>>, epoch: u64) -> bool {
    read.map_or(true, |session| {
        session.is_some_and(|s| {
            s["status"] == "active" && s["execution_epoch"].as_u64().unwrap_or(0) == epoch
        })
    })
}

#[cfg(test)]
mod refusal_tests {
    use super::{is_refusal, SessionAuthorityDenied, REFUSALS};

    #[test]
    fn only_refusals_count_as_no_access() {
        // Each text is one resolve_store really refuses with.
        let source = include_str!("lib.rs");
        for text in REFUSALS {
            assert!(
                source.contains(&format!("anyhow!(\"{text}\")"))
                    || source.contains(&format!("bail!(\"{text}\")")),
                "{text}"
            );
            assert!(is_refusal(&anyhow::anyhow!(text)));
        }
        assert!(is_refusal(&SessionAuthorityDenied.into()));
        assert!(!is_refusal(&anyhow::anyhow!("database is locked")));
        assert!(!is_refusal(&anyhow::anyhow!("pool timed out")));
    }
}

#[cfg(test)]
mod guard_tests {
    use super::still_available;
    use serde_json::json;

    #[test]
    fn only_a_read_showing_the_session_gone_stops_an_operation() {
        assert!(still_available(Err(anyhow::anyhow!("pool timed out")), 0));
        assert!(still_available(Ok(Some(json!({"status":"active"}))), 0));
        assert!(!still_available(Ok(None), 0));
        assert!(!still_available(Ok(Some(json!({"status":"archived"}))), 0));
        assert!(!still_available(
            Ok(Some(json!({"status":"active","execution_epoch":1}))),
            0
        ));
    }
}

#[derive(Clone)]
pub struct EngineChat;
impl webagent_engine::runtime::ports::ChatAuthority<Store> for EngineChat {
    type Binding = SessionAccess;
    fn resolve<'a>(
        &'a self,
        store: &'a Store,
        sid: &'a str,
        user: &'a str,
    ) -> impl std::future::Future<Output = Result<Self::Binding>> + Send + 'a {
        resolve_store(store, sid, user)
    }
    fn live_access<'a>(
        &'a self,
        store: &'a Store,
        user: &'a str,
        sid: &'a str,
        agent: &'a str,
    ) -> impl std::future::Future<Output = Result<webagent_access::authority::LiveAccess>> + Send + 'a
    {
        live_access(store, user, sid, agent)
    }
    fn operation<'a, T: Send + 'a, F: std::future::Future<Output = Result<T>> + Send + 'a>(
        &'a self,
        store: &'a Store,
        sid: &'a str,
        cancel: CancellationToken,
        operation: F,
    ) -> impl std::future::Future<Output = Result<T>> + Send + 'a {
        guard_operation(store, sid, cancel, operation)
    }
    fn agent_id<'a>(
        &'a self,
        store: &'a Store,
        sid: &'a str,
    ) -> impl std::future::Future<Output = Result<String>> + Send + 'a {
        async move {
            let session = active_session(store, sid).await?;
            Ok(session["agent_id"]
                .as_str()
                .unwrap_or("shared_default")
                .to_owned())
        }
    }
    fn session<'a>(
        &'a self,
        store: &'a Store,
        sid: &'a str,
    ) -> impl std::future::Future<Output = Result<std::sync::Arc<Value>>> + Send + 'a {
        active_session(store, sid)
    }
    fn messaging_owns(name: &str) -> bool {
        webagent_chat::messaging::owns(name)
    }
    fn outside_allowed<'a>(
        &'a self,
        store: &'a Store,
        run: &'a Value,
        _access: &'a webagent_access::authority::LiveAccess,
    ) -> impl std::future::Future<Output = Result<bool>> + Send + 'a {
        outside_allowed(store, run)
    }

    fn run_chat_exists<'a>(
        &'a self,
        store: &'a Store,
        run: &'a Value,
    ) -> impl std::future::Future<Output = Result<bool>> + Send + 'a {
        store.run_chat_exists(run)
    }
}

#[cfg(test)]
mod designer_chat_tests {
    use super::*;

    #[test]
    fn only_the_owner_of_a_hidden_chat_is_let_in_and_only_while_on() {
        assert_eq!(designer_chat_kind(true, true), DesignerChat::Own);
        assert_eq!(designer_chat_kind(true, false), DesignerChat::Not);
        assert_eq!(designer_chat_kind(false, true), DesignerChat::Not);
        assert_eq!(designer_chat_kind(false, false), DesignerChat::Not);
    }
}
