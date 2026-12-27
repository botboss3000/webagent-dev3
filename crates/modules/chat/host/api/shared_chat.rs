//! Browser-authenticated shared-session actions; each operation retains its actor.
use super::*;
use crate::shared_chat;
use crate::store::participation::ParticipationStoreExt;
use crate::store::shared_chat::SharedSessionAccessStoreExt;
use crate::store::shared_chat::{shown_name, PersonChange, SharedSessionStoreExt, Withdrawal};
use crate::store::StoreRootExt;
use crate::BackgroundTaskStoreExt;
use axum::Extension;
use webagent_access::chat_people::{self, HistoryFrom};
use webagent_access::membership::invitation_admits;
use webagent_access_host_storage::AccessPolicyStore;
use webagent_access_host_storage::AccessRepositoryStore;
use webagent_chat::shared::{InvitationRefused, NewLink, LONGEST_LINK};
use webagent_chat_host_storage::shared_chat::settings;
use webagent_chat_host_storage::SharedChatStore;

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Invite {
    client_request_id: String,
    expires_in: Option<u64>,
    /// People the link lets in; one when left out.
    max_joins: Option<u32>,
    /// Whether they see the whole chat; left out, as much of it as the person inviting sees.
    whole_history: Option<bool>,
}
/// A request without choices.
#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct NoChoices {}
#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct PeopleInvite {
    allowed: bool,
    expected_revision: u64,
}
#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Redeem {
    token: String,
    client_request_id: String,
}
#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Preview {
    token: String,
}
/// A guest sign-in for somebody who opened a link: the link and the name others will see.
#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct InvitedGuest {
    invitation: String,
    name: String,
}
#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Help {
    client_request_id: String,
}
pub(super) fn no_access() -> ApiError {
    ApiError(StatusCode::NOT_FOUND, "Session not found".into())
}
/// The answer to a failed [`shared_chat::resolve`]: "not found" only when it refuses. A busy or
/// failing server says nothing about the chat, and the page leaves a chat that is not found.
fn refused(error: anyhow::Error) -> ApiError {
    if shared_chat::is_refusal(&error) {
        no_access()
    } else {
        ApiError::from(error)
    }
}
pub(super) async fn access(
    app: &App,
    sid: &str,
) -> Result<crate::shared_chat::SessionAccess, ApiError> {
    shared_chat::resolve(app, sid, shared_chat::actor(app))
        .await
        .map_err(refused)
}
/// Only the chat's owner widens or narrows who is in it, and switches its agent.
fn owner_only(rights: &shared_chat::SessionAccess, message: &str) -> Result<(), ApiError> {
    if rights.is_owner() {
        Ok(())
    } else {
        Err(ApiError(StatusCode::FORBIDDEN, message.into()))
    }
}
/// Staff who come in answer the chat's request for a team member: a durable session update.
async fn resolve_help(app: &App, store: &Store, sid: &str, user: &str, agent: &str) -> Result<()> {
    if shared_chat::staff(store, user, agent).await? {
        store.shared_help_finish(sid, "resolved", user).await?;
        crate::wake::notify(app).await;
    }
    Ok(())
}
/// The one answer to every link that lets nobody in, whatever the reason.
fn dead_link() -> ApiError {
    ApiError(
        StatusCode::NOT_FOUND,
        "This link doesn't work any more".into(),
    )
}
/// The chat's own record, read now.
pub(super) async fn record(store: &Store, sid: &str) -> Result<Value, ApiError> {
    store
        .get(&format!("session:{sid}"))
        .await?
        .ok_or_else(no_access)
}
/// Whether this person may make links to the chat: its owner, or somebody who joined it while the
/// owner lets joined people invite. The agent has to allow sharing as well.
fn may_invite(rights: &shared_chat::SessionAccess, session: &Value) -> bool {
    rights.is_owner()
        || (rights.kind == shared_chat::AccessKind::Participant && chat_people::may_invite(session))
}
async fn sharing(Extension(app): Extension<App>, Path(sid): Path<String>) -> Api {
    let rights = access(&app, &sid).await?;
    let store = app.store.for_user(&rights.owner_id).await?;
    let policy = shared_chat::policy(&store, &rights.agent_id).await?;
    let session = record(&store, &sid).await?;
    let actor = rights.actor_id.as_str();
    let write = rights.can_write();
    let mut people = Vec::new();
    let mut in_chat = std::collections::HashSet::new();
    for row in store.shared_participants(&sid).await? {
        let user = row["user_id"].as_str().ok_or_else(no_access)?.to_owned();
        let owner = row["role"] == chat_people::OWNER;
        people.push(json!({
            "display_name": shown_name(&store, &user).await?,
            "role": if owner { chat_people::OWNER } else { chat_people::PARTICIPANT },
            "guest": session["people"]["members"][&user]["guest"] == true,
            "joined_at": row["joined_at"],
            "you": user == actor,
            "user_id": user,
        }));
        in_chat.insert(user);
    }
    let staff = session["operator_joined"].as_object().into_iter().flatten();
    for (user, joined) in staff {
        if *joined == true && in_chat.insert(user.clone()) {
            people.push(json!({
                "display_name": shown_name(&store, user).await?,
                "role": chat_people::STAFF,
                "guest": false,
                "joined_at": null,
                "you": user == actor,
                "user_id": user,
            }));
        }
    }
    let can_invite = policy.shareable && may_invite(&rights, &session);
    let mut invitations = match (rights.is_owner(), can_invite) {
        (true, _) => store.shared_invites(&sid, None).await?,
        (false, true) => store.shared_invites(&sid, Some(actor)).await?,
        (false, false) => vec![],
    };
    let mut makers = std::collections::HashMap::new();
    for link in &mut invitations {
        let maker = link["issuer_id"].as_str().unwrap_or_default().to_owned();
        if !makers.contains_key(&maker) {
            makers.insert(maker.clone(), shown_name(&store, &maker).await?);
        }
        link["mine"] = json!(maker == actor);
        link["made_by_name"] = json!(makers[&maker]);
        if let Some(fields) = link.as_object_mut() {
            fields.remove("issuer_id");
        }
    }
    let (last_seq, unread) = super::people_messages::state(&store, &session, &rights).await?;
    let others = session["people"]["members"]
        .as_object()
        .is_some_and(|members| members.keys().any(|id| *id != rights.owner_id));
    let limits = settings();
    Ok(Json(json!({
        "policy": policy,
        "participation": store.participation_state(&sid).await?,
        "help": store
            .get(&format!("shared_help:{sid}"))
            .await?
            .unwrap_or(json!({"status":"none"})),
        "access": {
            "can_send": write,
            "can_control": rights.is_owner(),
            "can_invite": can_invite,
            "can_leave": !rights.is_owner() && in_chat.contains(actor),
            "can_remove": rights.is_owner(),
            "can_give_whole_history": write && rights.history == HistoryFrom::Whole,
            "observer": !write,
        },
        "people": {
            "revision": session["people"]["revision"].as_u64().unwrap_or(0),
            "last_seq": last_seq,
            "unread": unread,
            "joined_can_invite": chat_people::may_invite(&session),
            "shown": last_seq > 0 || others || in_chat.len() > 1,
        },
        "history_from": rights.history != HistoryFrom::Whole,
        "links": {"group_default": limits.group_link_default, "group_max": limits.group_link_max},
        "participants": people,
        "invitations": invitations,
    })))
}
async fn issue(
    Extension(app): Extension<App>,
    Path(sid): Path<String>,
    Json(body): Json<Invite>,
) -> Api {
    let _guard = app.gate.lock().await;
    let rights = access(&app, &sid).await?;
    if !rights.can_write()
        || !shared_chat::policy(&app.store, &rights.agent_id)
            .await?
            .shareable
    {
        return Err(no_access());
    }
    let store = app.store.for_user(&rights.owner_id).await?;
    if !may_invite(&rights, &record(&store, &sid).await?) {
        return Err(ApiError(
            StatusCode::FORBIDDEN,
            "Only the chat owner can invite".into(),
        ));
    }
    // Nobody gives more of the chat than they see themselves.
    let sees_whole = rights.history == HistoryFrom::Whole;
    let whole_history = body.whole_history.unwrap_or(sees_whole);
    if whole_history && !sees_whole {
        return Err(ApiError(
            StatusCode::FORBIDDEN,
            "You joined later, so your links show the chat from now on".into(),
        ));
    }
    let link = NewLink {
        request_id: &body.client_request_id,
        ttl: body.expires_in.unwrap_or(86400),
        max_joins: body.max_joins.unwrap_or(1),
        whole_history,
    };
    if link.request_id.is_empty()
        || link.request_id.len() > 128
        || link.ttl == 0
        || link.ttl > LONGEST_LINK
    {
        return Err(bad("Invalid invitation expiration or request ID"));
    }
    let most = settings().group_link_max;
    if !(1..=most).contains(&link.max_joins) {
        return Err(bad(&format!("A link can let in 1 to {most} people")));
    }
    store
        .shared_invite_issue(&sid, &rights.actor_id, &link)
        .await
        .map(Json)
        .map_err(|error| match error.downcast_ref::<InvitationRefused>() {
            Some(refused) => conflict(&refused.to_string()),
            None => error.into(),
        })
}
/// The token of a link again, for whoever made it and the owner. It is made from the link's row:
/// only its hash is stored.
async fn link(
    Extension(app): Extension<App>,
    Path((sid, id)): Path<(String, String)>,
    Json(NoChoices {}): Json<NoChoices>,
) -> Api {
    let _guard = app.gate.lock().await;
    let rights = access(&app, &sid).await?;
    let (maker, token) = app
        .store
        .shared_invite_token(&sid, &id)
        .await?
        .ok_or_else(dead_link)?;
    if !rights.is_owner() && maker != rights.actor_id {
        return Err(dead_link());
    }
    Ok(Json(json!({"token":token})))
}
async fn revoke(Extension(app): Extension<App>, Path((sid, id)): Path<(String, String)>) -> Api {
    let _guard = app.gate.lock().await;
    let rights = access(&app, &sid).await?;
    let issuer = (!rights.is_owner()).then_some(rights.actor_id.as_str());
    let revoked = app.store.shared_invite_revoke(&sid, &id, issuer).await?;
    if !revoked && !rights.is_owner() {
        return Err(ApiError(
            StatusCode::FORBIDDEN,
            "Only the chat owner or whoever made this link can turn it off".into(),
        ));
    }
    Ok(Json(json!({"revoked":true})))
}
/// The owner lets joined people invite others, or no longer: then the links the others made stop
/// working. They are also turned off when it is switched on, so none from before comes back.
async fn people_invite(
    Extension(app): Extension<App>,
    Path(sid): Path<String>,
    Json(body): Json<PeopleInvite>,
) -> Api {
    let _guard = app.gate.lock().await;
    let rights = access(&app, &sid).await?;
    owner_only(&rights, "Only the chat owner can change who may invite")?;
    let store = app.store.for_user(&rights.owner_id).await?;
    let revision = store
        .set_people_invite(&sid, body.allowed, body.expected_revision)
        .await?
        .ok_or_else(|| conflict("Something changed in this chat. Reload it and try again."))?;
    if !body.allowed || revision != body.expected_revision {
        store
            .shared_revoke_invites_of_others(&sid, &rights.owner_id)
            .await?;
    }
    crate::wake::notify(&app).await;
    Ok(Json(json!({"allowed":body.allowed,"revision":revision})))
}
/// Whether `maker`'s link may still let someone into the chat: the owner's, or that of somebody
/// who is in it, may invite and gives no more of the chat than they see themselves.
async fn maker_may_invite(
    app: &App,
    link: &webagent_chat::shared::Invitation,
    owner: &str,
    session: &Value,
) -> Result<bool> {
    let maker = link.issuer_id.as_str();
    Ok(maker == owner
        || (chat_people::may_invite(session)
            && app
                .store
                .shared_is_participant(&link.session_id, maker)
                .await?
            && (!link.whole_history
                || chat_people::history_from(session, maker) == HistoryFrom::Whole)))
}
/// What a link that still works leads to, read now.
struct Opened {
    link: webagent_chat::shared::Invitation,
    owner: String,
    agent: String,
    /// The person asking is in the chat already.
    inside: bool,
    store: Store,
    session: Value,
}
/// The chat behind a link that `user` (empty: nobody signed in) may still use, or the one answer
/// to dead links.
async fn open_link(app: &App, token: &str, user: &str) -> Result<Opened, ApiError> {
    let link = app
        .store
        .shared_invite_session_for(token, user)
        .await?
        .ok_or_else(dead_link)?;
    let (owner, agent, inside) = app
        .store
        .shared_standing(&link.session_id, user)
        .await?
        .ok_or_else(dead_link)?;
    let store = app.store.for_user(&owner).await?;
    let session = record(&store, &link.session_id)
        .await
        .map_err(|_| dead_link())?;
    if session["status"] != "active" {
        return Err(dead_link());
    }
    Ok(Opened {
        link,
        owner,
        agent,
        inside,
        store,
        session,
    })
}
/// Whether the agent still shares its chats and, for somebody not in yet, the link's maker may
/// invite and there is room. `live` is what whoever asks may do with the agent.
async fn lets_in(
    app: &App,
    opened: &Opened,
    live: &crate::access::authority::LiveAccess,
) -> Result<bool, ApiError> {
    if !live.agent_enabled
        || live.blocked.is_some()
        || !shared_chat::policy(&app.store, &opened.agent)
            .await?
            .shareable
    {
        return Ok(false);
    }
    if opened.inside {
        return Ok(true);
    }
    let sid = opened.link.session_id.as_str();
    let people = app.store.shared_participants(sid).await?.len() - 1;
    Ok(people < settings().people_per_chat as usize
        && maker_may_invite(app, &opened.link, &opened.owner, &opened.session).await?)
}
type Peer = Option<Extension<axum::extract::ConnectInfo<std::net::SocketAddr>>>;
/// Counts one look at a link, or guest sign-in with one, by this address, also for a dead link:
/// links cannot be tried out in numbers.
async fn count_link(app: &App, peer: Peer, headers: &HeaderMap) -> Result<(), ApiError> {
    let client = crate::account_authentication::throttle_client(app, peer, headers)?;
    let limits = crate::request_limits::limits(app);
    let kind = webagent_accounts::Admission::Invitation;
    if app
        .login_attempts
        .admit_with(&limits, kind, client, "", crate::now())
        .await
    {
        return Ok(());
    }
    Err(ApiError(
        StatusCode::TOO_MANY_REQUESTS,
        "Try again in one minute".into(),
    ))
}
/// What the join page shows of a link before anybody uses it, signed in or not: who invites, the
/// agent, and whether a guest may come in. Nothing of the chat itself or of who else is in it.
pub(crate) async fn preview(
    State(app): State<App>,
    extensions: axum::http::Extensions,
    peer: Peer,
    headers: HeaderMap,
    Json(body): Json<Preview>,
) -> Api {
    count_link(&app, peer, &headers).await?;
    let user = extensions
        .get::<App>()
        .map(|caller| shared_chat::actor(caller).to_owned());
    let _read = app.gate.shared().await;
    let opened = open_link(&app, &body.token, user.as_deref().unwrap_or("")).await?;
    let already_in = opened.inside || user.as_deref() == Some(opened.owner.as_str());
    let reader = user.as_deref().unwrap_or(&opened.owner);
    if user.as_deref() != Some(opened.owner.as_str()) {
        let live = app.store.live_access(reader, &opened.agent).await?;
        if !lets_in(&app, &opened, &live).await? {
            return Err(dead_link());
        }
    }
    if user.is_some()
        && app
            .store
            .refuse_test_mix(&opened.owner, reader)
            .await
            .is_err()
    {
        return Err(dead_link());
    }
    let (agent_name, color, image): (String, String, String) =
        sqlx::query_as("SELECT name,avatar_color,avatar_image FROM agents WHERE id=?")
            .bind(&opened.agent)
            .fetch_one(&app.store.for_agent(&opened.agent).await?.agent_pool)
            .await
            .map_err(anyhow::Error::from)?;
    let inviter = opened.link.issuer_id.as_str();
    let inviter_name = chat_people::shown_as(
        &shown_name(&app.store, inviter).await?,
        chat_people::is_guest(&opened.session, inviter),
    );
    let guest_allowed = webagent_app_access::guest_rules::invited_guest_target(&app, &opened.agent)
        .await?
        .is_some();
    let signed_in_as = match user.as_deref() {
        Some(user) => Some(shown_name(&app.store, user).await?),
        None => None,
    };
    Ok(Json(json!({
        "inviter_name": inviter_name,
        "agent_name": agent_name,
        "agent_avatar": {"avatar_color": color, "avatar_image": image},
        "whole_history": opened.link.whole_history,
        "guest_allowed": guest_allowed,
        "signed_in_as": signed_in_as,
        "already_in": already_in,
    })))
}
/// The app's guest sign-in. With `invitation` the link stands in for the Share link of an
/// agent that takes visitors, and the guest gets the name they typed; the page then redeems the link, which is what
/// takes a place. Without it, the ordinary guest sign-in.
pub(crate) async fn guest_login(
    State(app): State<App>,
    peer: Peer,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> std::result::Result<Response, ApiError> {
    if body.get("invitation").is_none() {
        return registration::guest_login(State(app), peer, headers, Json(body)).await;
    }
    let body: InvitedGuest =
        serde_json::from_value(body).map_err(|_| bad("Invitation and name required"))?;
    count_link(&app, peer, &headers).await?;
    let name = webagent_accounts::registration_api::guest_name(&body.name)
        .ok_or_else(|| bad("Enter a name of 1 to 40 characters, without line breaks"))?;
    let target = {
        let _read = app.gate.shared().await;
        let opened = open_link(&app, &body.invitation, "").await?;
        let live = app.store.live_access(&opened.owner, &opened.agent).await?;
        if !lets_in(&app, &opened, &live).await? {
            return Err(dead_link());
        }
        webagent_app_access::guest_rules::invited_guest_target(&app, &opened.agent).await?
    };
    // Making the guest takes the gate itself and counts every guest limit.
    registration::guest_login_to(&app, peer, &headers, target, Some(name)).await
}
async fn redeem(Extension(app): Extension<App>, Json(body): Json<Redeem>) -> Api {
    if body.client_request_id.is_empty() || body.client_request_id.len() > 128 {
        return Err(bad("Request ID required"));
    }
    let _guard = app.gate.lock().await;
    let user = shared_chat::actor(&app);
    let account = app.store.account_by_id(user).await?.ok_or_else(no_access)?;
    if !crate::access::Principal::from_account(&account)?.active() {
        return Err(no_access());
    }
    let found = open_link(&app, &body.token, user).await?;
    let opened = Json(json!({"session_id":found.link.session_id,"agent_id":found.agent}));
    if found.owner == user {
        // The owner is in already: the link stays unused for the person it is for.
        return Ok(opened);
    }
    let live = app.store.live_access(user, &found.agent).await?;
    if !live.principal.active()
        || app.store.refuse_test_mix(&found.owner, user).await.is_err()
        || !lets_in(&app, &found, &live).await?
    {
        return Err(dead_link());
    }
    if !live.admitted()
        && !shared_chat::guest_welcome(&app.store, live.principal.role, &found.agent).await?
    {
        // The link works, only not without an account: the join page asks to sign in.
        return Err(ApiError(
            StatusCode::UNAUTHORIZED,
            "Sign in to join this chat.".into(),
        ));
    }
    let Opened {
        link,
        owner,
        agent,
        inside,
        store,
        session,
    } = found;
    let sid = link.session_id.as_str();
    // The agent's own decision about the person beats an invitation; checked before the link is
    // used up.
    let membership = app.store.agent_membership(user, &agent).await?;
    let revoked = live.relationship == crate::access::Relationship::Revoked
        || membership
            .as_ref()
            .is_some_and(|value| value["relationship"] == "revoked");
    if revoked && !invitation_admits(membership.as_ref()) {
        return Err(ApiError(
            StatusCode::FORBIDDEN,
            "You can't use this agent.".into(),
        ));
    }
    if inside {
        // Somebody who is in keeps the part they see, and the link its place.
        return Ok(opened);
    }
    let name = shown_name(&app.store, user).await?;
    let owner_name = shown_name(&app.store, &owner).await?;
    let change = |change| {
        store.publish_shared_change(
            sid,
            user,
            &name,
            chat_people::PARTICIPANT,
            &owner_name,
            change,
        )
    };
    // Left with their access gone but the record not reached: finish that first, so this link and
    // not the earlier one decides what they see.
    if chat_people::is_joined(&session, user) && session["operator_joined"][user] != true {
        change(PersonChange::Left).await?;
    }
    // The chat's own record first: a crash in between leaves Auto off with nobody in, never on
    // with somebody in.
    let announced = change(PersonChange::Joined {
        whole_history: link.whole_history,
        guest: account["role"] == "guest",
    })
    .await?;
    if app
        .store
        .shared_invite_redeem(&body.token, user)
        .await
        .is_err()
    {
        if announced {
            change(PersonChange::Left).await?;
        }
        return Err(dead_link());
    }
    resolve_help(&app, &store, sid, user, &agent).await?;
    Ok(opened)
}
async fn join(Extension(app): Extension<App>, Path(sid): Path<String>) -> Api {
    let _guard = app.gate.lock().await;
    let user = shared_chat::actor(&app);
    let rights = shared_chat::resolve(&app, &sid, user)
        .await
        .map_err(refused)?;
    if !shared_chat::staff(&app.store, user, &rights.agent_id).await? {
        return Err(no_access());
    }
    app.store
        .refuse_test_mix(&rights.owner_id, user)
        .await
        .map_err(|_| no_access())?;
    if rights.is_owner() {
        // In already; nobody else came in.
        return Ok(Json(json!({"session_id":sid,"joined":true})));
    }
    let store = app.store.for_user(&rights.owner_id).await?;
    store.operator_join(&sid, user).await?;
    let profile = app.store.user_profile(user).await?.unwrap_or(json!({}));
    store
        .publish_shared_change(
            &sid,
            user,
            profile["display_name"].as_str().unwrap_or("Agent Operator"),
            chat_people::STAFF,
            &shown_name(&app.store, &rights.owner_id).await?,
            PersonChange::JOINED_WHOLE,
        )
        .await?;
    Ok(Json(json!({"session_id":sid,"joined":true})))
}
/// The owner takes someone out of the chat, or a person leaves it. Works while the agent does not
/// allow sharing. Their access goes first, so nothing of theirs goes on if the rest is cut
/// short; the same call again finishes it.
async fn remove_person(
    Extension(app): Extension<App>,
    Path((sid, person)): Path<(String, String)>,
) -> Api {
    let guard = app.gate.lock().await;
    let caller = shared_chat::actor(&app).to_owned();
    let (owner, agent, caller_in) = app
        .store
        .shared_standing(&sid, &caller)
        .await?
        .ok_or_else(no_access)?;
    let store = app.store.for_user(&owner).await?.for_agent(&agent).await?;
    let session = store
        .get(&format!("session:{sid}"))
        .await?
        .filter(|session| session["status"] != "deleted")
        .ok_or_else(no_access)?;
    // Known to the chat: in it now, or in it before.
    let known = |user: &str, participant: bool| {
        participant
            || session["operator_joined"][user] == true
            || chat_people::speaker(&session, user).is_some()
    };
    let owns = caller == owner;
    if !owns && !known(&caller, caller_in) {
        return Err(no_access());
    }
    if !owns && person != caller {
        return Err(ApiError(
            StatusCode::FORBIDDEN,
            "Only the chat owner can remove someone".into(),
        ));
    }
    if person == owner {
        return Err(bad("The owner cannot be taken out of their own chat"));
    }
    let person_in = app
        .store
        .shared_standing(&sid, &person)
        .await?
        .is_some_and(|(_, _, joined)| joined);
    if !known(&person, person_in) {
        return Err(ApiError(
            StatusCode::NOT_FOUND,
            "That person is not in this chat".into(),
        ));
    }
    let left = app
        .store
        .shared_leave(&sid, &person, owns && person_in)
        .await?;
    let role = if session["operator_joined"][&person] == true {
        chat_people::STAFF
    } else {
        chat_people::PARTICIPANT
    };
    let announced = store
        .publish_shared_change(
            &sid,
            &person,
            &shown_name(&app.store, &person).await?,
            role,
            &shown_name(&app.store, &owner).await?,
            if owns {
                PersonChange::Removed
            } else {
                PersonChange::Left
            },
        )
        .await?;
    // Stopping a run takes the gate itself.
    drop(guard);
    let mut scoped = app.clone();
    scoped.store = store;
    scoped.chat_actor = Some(caller);
    stop_persons_work(&scoped, &sid, &person).await?;
    crate::wake::notify(&app).await;
    Ok(Json(json!({"removed":left || announced})))
}
/// The author, or the chat's owner, takes back a message that still waits for its turn.
async fn withdraw(
    Extension(app): Extension<App>,
    Path((sid, message)): Path<(String, String)>,
) -> Api {
    let _guard = app.gate.lock().await;
    let rights = access(&app, &sid).await?;
    let store = app.store.for_user(&rights.owner_id).await?;
    match store
        .withdraw_queued(&sid, &message, &rights.actor_id)
        .await?
    {
        Withdrawal::Done => Ok(Json(json!({"withdrawn":true}))),
        Withdrawal::NotWaiting => Err(ApiError(
            StatusCode::NOT_FOUND,
            "That message is no longer waiting".into(),
        )),
        Withdrawal::NotTheirs => Err(ApiError(
            StatusCode::FORBIDDEN,
            "Only the chat owner or its author can take this message back".into(),
        )),
    }
}
/// Ends every unfinished run `person` asked for in the chat, with what those runs left going in the
/// background, and withdraws their message still under review. `app` acts on the chat owner's store.
async fn stop_persons_work(app: &App, sid: &str, person: &str) -> Result<(), ApiError> {
    let pending = app.store.get(&format!("manager_pending:{sid}")).await?;
    if let Some(id) = pending.as_ref().and_then(|pending| pending["id"].as_str()) {
        let review = app.store.get(&format!("manager_review:{id}")).await?;
        if review.is_some_and(|review| review["message"]["author_id"] == person) {
            settled(crate::manager::cancel_held(app, id).await)?;
        }
    }
    for run in app.store.active_runs_for(sid).await? {
        let Some(id) = run["id"].as_str() else {
            continue;
        };
        if run["requester_user_id"] == person {
            settled(super::chat::stop_run_as_owner(app, id).await)?;
        }
    }
    for mut task in app.store.background_scan(Some(sid)).await? {
        let run = app.run_fields(task["run_id"].as_str().unwrap_or("")).await;
        if !run.is_ok_and(|run| run["requester_user_id"] == person) {
            continue;
        }
        // The worker renews a running task meanwhile, so a lost race is tried again.
        for _ in 0..5 {
            if !matches!(task["status"].as_str(), Some("queued" | "running")) {
                break;
            }
            let revision = task["revision"].as_u64().unwrap_or(0);
            webagent_app_runs::stop_task(&mut task, true);
            if app.store.background_cas(&task, Some(revision)).await? {
                break;
            }
            let id = task["id"].as_str().unwrap_or("").to_owned();
            match app.store.background_get(&id).await? {
                Some(current) => task = current,
                None => break,
            }
        }
    }
    Ok(())
}
/// Work that finished or was decided meanwhile needs no stop.
fn settled<T>(outcome: Result<T, ApiError>) -> Result<(), ApiError> {
    match outcome {
        Err(error) if !matches!(error.0, StatusCode::CONFLICT | StatusCode::NOT_FOUND) => {
            Err(error)
        }
        _ => Ok(()),
    }
}
/// How many people are in this agent's chats and in how many chats: what turning sharing off
/// takes away. Counts only, for the agent's staff.
async fn shared_people(Extension(app): Extension<App>, Path(agent): Path<String>) -> Api {
    if !shared_chat::staff(&app.store, shared_chat::actor(&app), &agent).await? {
        return Err(no_access());
    }
    let (people, chats) = app.store.shared_people_of_agent(&agent).await?;
    Ok(Json(json!({"people":people,"chats":chats})))
}
async fn operator_reply(
    Extension(app): Extension<App>,
    Path(sid): Path<String>,
    Json(body): Json<Value>,
) -> Api {
    let _guard = app.gate.lock().await;
    let actor = shared_chat::actor(&app);
    let rights = shared_chat::resolve(&app, &sid, actor)
        .await
        .map_err(refused)?;
    if !shared_chat::staff(&app.store, actor, &rights.agent_id).await? {
        return Err(no_access());
    }
    if body.as_object().is_none_or(|o| {
        o.keys()
            .any(|k| !matches!(k.as_str(), "text" | "client_message_id" | "attachment_ids"))
    }) || body["attachment_ids"]
        .as_array()
        .is_some_and(|a| !a.is_empty())
    {
        return Err(bad("Operator replies support text only"));
    }
    let text = body["text"]
        .as_str()
        .filter(|v| !v.trim().is_empty() && v.len() <= 65536)
        .ok_or_else(|| bad("Message text required"))?;
    let request = super::required(&body, "client_message_id", 128)?;
    let store = app.store.for_user(&rights.owner_id).await?;
    let session = store
        .get(&format!("session:{sid}"))
        .await?
        .ok_or_else(no_access)?;
    if session["conversation_privacy"] != "operator_reviewable"
        || session["operator_joined"][actor] != true
    {
        return Err(no_access());
    }
    let rid = format!("operator:{}", crate::digest(&json!([sid, actor, request])));
    let receipt = format!("receipt:message:{sid}:{actor}:{request}");
    let result = json!({"run_id":null,"operator_reply":true});
    let docs = vec![(
        receipt,
        json!({"digest":crate::digest(&body),"result":result}),
    )];
    let value=store.admit_shared_message(docs,&sid,"human_message",&json!({"role":"user","content":text,"run_id":rid,"author_id":actor,"message_kind":"operator"})).await?;
    Ok(Json(value))
}
async fn discover(Extension(app): Extension<App>, Path(agent): Path<String>) -> Api {
    let user = shared_chat::actor(&app);
    let _ = shared_chat::policy(&app.store, &agent).await?;
    if !app.store.live_access(user, &agent).await?.agent_enabled
        || !shared_chat::staff(&app.store, user, &agent).await?
    {
        return Err(no_access());
    }
    let mut sessions = vec![];
    for directory in app.store.shared_all_sessions().await? {
        if directory["agent_id"] != agent {
            continue;
        }
        let owner = directory["owner_id"].as_str().unwrap();
        let sid = directory["session_id"].as_str().unwrap();
        let store = app.store.for_user(owner).await?;
        if let Some(session) = store.get(&format!("session:{sid}")).await? {
            if session["status"] != "active"
                || session["conversation_privacy"] != "operator_reviewable"
            {
                continue;
            }
            // Pending help requests surface first so staff can use this list as a handoff inbox.
            let help = store
                .get(&format!("shared_help:{sid}"))
                .await?
                .filter(|h| h["status"] == "pending");
            sessions.push(json!({"id":sid,"title":session["title"],"agent_id":agent,"can_observe":true,"can_join":true,
                "help_pending":help.is_some(),"help_requested_at":help.map(|h|h["requested_at"].clone())}));
        }
    }
    sessions.sort_by_key(|s| {
        (
            s["help_pending"] != true,
            std::cmp::Reverse(s["help_requested_at"].as_u64().unwrap_or(0)),
        )
    });
    Ok(Json(json!({"sessions":sessions})))
}
async fn help(
    Extension(app): Extension<App>,
    Path(sid): Path<String>,
    Json(body): Json<Help>,
) -> Api {
    let _guard = app.gate.lock().await;
    let rights = access(&app, &sid).await?;
    if !rights.can_write()
        || !shared_chat::policy(&app.store, &rights.agent_id)
            .await?
            .help
    {
        return Err(no_access());
    }
    if body.client_request_id.is_empty() || body.client_request_id.len() > 128 {
        return Err(bad("Request ID required"));
    }
    let store = app.store.for_user(&rights.owner_id).await?;
    Ok(Json(
        store
            .shared_help_request(&sid, &rights.actor_id, &body.client_request_id, None)
            .await?,
    ))
}
async fn cancel_help(Extension(app): Extension<App>, Path(sid): Path<String>) -> Api {
    let _guard = app.gate.lock().await;
    let rights = access(&app, &sid).await?;
    if !rights.can_write() {
        return Err(no_access());
    }
    let store = app.store.for_user(&rights.owner_id).await?;
    let help = store
        .shared_help_finish(&sid, "cancelled", &rights.actor_id)
        .await?;
    crate::wake::notify(&app).await;
    Ok(Json(help))
}
pub fn router() -> Router<App> {
    Router::new()
        .route("/sessions/{sid}/sharing", get(sharing))
        .route("/sessions/{sid}/invitations", post(issue))
        .route(
            "/sessions/{sid}/invitations/{id}",
            axum::routing::delete(revoke),
        )
        .route("/sessions/{sid}/invitations/{id}/link", post(link))
        .route(
            "/sessions/{sid}/people-invite",
            axum::routing::put(people_invite),
        )
        .route("/chat-invitations/redeem", post(redeem))
        .route("/sessions/{sid}/join", post(join))
        .route(
            "/sessions/{sid}/people/{user}",
            axum::routing::delete(remove_person),
        )
        .route(
            "/sessions/{sid}/queued/{message_id}",
            axum::routing::delete(withdraw),
        )
        .route("/agents/{id}/shared-people", get(shared_people))
        .route("/sessions/{sid}/operator-replies", post(operator_reply))
        .route("/agents/{id}/shared-sessions", get(discover))
        .route("/sessions/{sid}/help", post(help).delete(cancel_help))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::shared_chat::SharedSessionAccessStoreExt;
    use sqlx::Row;
    use tower::ServiceExt;
    async fn set_policy(app: &App, policy: shared_chat::SharedChatPolicy) {
        let row = sqlx::query("SELECT metadata FROM agents WHERE id='shared_default'")
            .fetch_one(&app.store.agent_pool)
            .await
            .unwrap();
        let mut metadata = app
            .store
            .unseal(&row.get::<Vec<u8>, _>("metadata"))
            .unwrap();
        metadata["shared_chat"] = serde_json::to_value(policy).unwrap();
        sqlx::query("UPDATE agents SET metadata=?,revision=revision+1 WHERE id='shared_default'")
            .bind(app.store.seal_agent(&metadata).unwrap())
            .execute(&app.store.agent_pool)
            .await
            .unwrap();
    }
    /// Lets the chats of another agent than the default one be shared.
    async fn allow_sharing(app: &App, agent: &str) {
        let store = app.store.for_agent(agent).await.unwrap();
        let raw: Vec<u8> = sqlx::query_scalar("SELECT metadata FROM agents WHERE id=?")
            .bind(agent)
            .fetch_one(&store.agent_pool)
            .await
            .unwrap();
        let mut metadata = store.unseal(&raw).unwrap();
        metadata["shared_chat"] = serde_json::to_value(shared_chat::SharedChatPolicy {
            shareable: true,
            ..Default::default()
        })
        .unwrap();
        sqlx::query("UPDATE agents SET metadata=?,revision=revision+1 WHERE id=?")
            .bind(store.seal_agent(&metadata).unwrap())
            .bind(agent)
            .execute(&store.agent_pool)
            .await
            .unwrap();
    }
    /// A page leaves a chat answered with 404, so only a refusal may give one.
    #[tokio::test]
    async fn only_a_refusal_is_answered_as_no_chat() {
        for (error, status) in [
            (sqlx::Error::PoolTimedOut.into(), 503),
            (anyhow::anyhow!("database is locked"), 500),
            (anyhow::anyhow!("Session not found"), 404),
            (shared_chat::SessionAuthorityDenied.into(), 404),
        ] {
            assert_eq!(refused(error).0.as_u16(), status);
        }
        let (_root, app) = crate::runtime_tests::fixture().await;
        let stranger = active_user(&app, "refused-stranger").await;
        let sid = crate::runtime_tests::conversation(&app).await;
        let mut other = app.clone();
        other.chat_actor = Some(stranger);
        for (app, sid) in [(&other, sid.as_str()), (&app, "no-such-chat")] {
            let answer = access(app, sid).await.err().expect("refused");
            assert_eq!(answer.0, StatusCode::NOT_FOUND);
        }
        assert!(access(&app, &sid).await.is_ok());
    }
    /// Test accounts and people never share a conversation, either way round; people with
    /// people and test accounts with test accounts still do.
    #[tokio::test]
    async fn test_accounts_and_people_never_share_a_conversation() {
        let (_root, app) = crate::runtime_tests::fixture().await;
        let alice = active_user(&app, "mix-alice").await;
        let bob = active_user(&app, "mix-bob").await;
        let visitor = app
            .store
            .accounts_repository()
            .create_test_guest_account(crate::access::initial_guest_access())
            .await
            .unwrap();
        let visitor = visitor["user_id"].as_str().unwrap().to_owned();
        for (owner, sid) in [(alice.as_str(), "mix-real"), ("test_free", "mix-test")] {
            app.store
                .register_shared_session(owner, sid, "shared_default")
                .await
                .unwrap();
        }
        assert!(app
            .store
            .shared_join("mix-real", "test_free")
            .await
            .is_err());
        assert!(app.store.shared_join("mix-test", &bob).await.is_err());
        assert!(app.store.shared_join("mix-real", &bob).await.unwrap());
        assert!(app.store.shared_join("mix-test", &visitor).await.unwrap());
        let issued = app
            .store
            .shared_invite_issue(
                "mix-real",
                &alice,
                &NewLink::one_person("mix-request", 3600),
            )
            .await
            .unwrap();
        let token = issued["token"].as_str().unwrap();
        assert!(app
            .store
            .shared_invite_redeem(token, "test_free")
            .await
            .is_err());
        // The refusal used nothing: a person still redeems the same invitation.
        let carol = active_user(&app, "mix-carol").await;
        assert_eq!(
            app.store.shared_invite_redeem(token, &carol).await.unwrap(),
            ("mix-real".to_owned(), true)
        );
        assert!(app
            .store
            .refuse_test_mix("test_free", "admin")
            .await
            .is_err());
        assert!(app.store.refuse_test_mix(&alice, "admin").await.is_ok());
    }
    async fn active_user(app: &App, name: &str) -> String {
        let account = app
            .store
            .create_user_account(name, "fixture-long-password-hash")
            .await
            .unwrap();
        let id = account["user_id"].as_str().unwrap();
        app.store
            .update_account_access(id, 1, crate::access::AccountStatus::Active, "free")
            .await
            .unwrap();
        id.into()
    }
    async fn cookie(app: &App, user: &str) -> String {
        let account = app.store.account_by_id(user).await.unwrap().unwrap();
        let token = crate::uuid();
        app.store.put(&format!("auth:{}",crate::digest(&json!(token))),&json!({"user_id":user,"csrf":"fixture","expires":crate::now()+3600,"generation":account["generation"]})).await.unwrap();
        format!("v3_session={token}")
    }
    fn request(
        method: &str,
        url: &str,
        cookie: &str,
        body: Value,
    ) -> axum::http::Request<axum::body::Body> {
        axum::http::Request::builder()
            .method(method)
            .uri(url)
            .header("cookie", cookie)
            .header("content-type", "application/json")
            .header("x-csrf-token", "fixture")
            .body(axum::body::Body::from(body.to_string()))
            .unwrap()
    }
    async fn body(response: axum::response::Response) -> Value {
        serde_json::from_slice(
            &axum::body::to_bytes(response.into_body(), 1024 * 1024)
                .await
                .unwrap(),
        )
        .unwrap()
    }
    /// An invitation lets a guest in only where the agent takes visitors, and closing it to them
    /// ends what they had; a person with an account keeps the shared chat.
    #[tokio::test]
    async fn a_guest_joins_and_stays_in_a_shared_chat_only_while_the_agent_takes_visitors() {
        use webagent_access_host_storage::AccountsInit;
        use webagent_accounts_host::AccountsStore;
        const AGENT: &str = "shared-agent";
        let (_root, app) = crate::runtime_tests::fixture().await;
        app.store.set_registration_policy("open").unwrap();
        crate::runtime_tests::admin_agent(&app, AGENT).await;
        allow_sharing(&app, AGENT).await;
        let sid = "guest-shared";
        app.store
            .put(
                &format!("session:{sid}"),
                &json!({"id":sid,"agent_id":AGENT,"title":"Shared"}),
            )
            .await
            .unwrap();
        app.store
            .register_shared_session("admin", sid, AGENT)
            .await
            .unwrap();
        let guest = app.store.create_guest_account().await.unwrap();
        let guest = guest["user_id"].as_str().unwrap().to_owned();
        let person = active_user(&app, "shared-person").await;
        let router = crate::router(app.clone());
        for (visitors, user, joins) in [
            (false, &guest, false),
            (false, &person, true),
            (true, &guest, true),
        ] {
            let value = json!({"visitor_access":visitors});
            crate::runtime_tests::set_member_access(&app, AGENT, value).await;
            let invitation = app
                .store
                .shared_invite_issue(sid, "admin", &NewLink::one_person(&crate::uuid(), 3600))
                .await
                .unwrap();
            let redeem = json!({"token":invitation["token"],"client_request_id":"redeem"});
            let own = cookie(&app, user).await;
            let answer = router
                .clone()
                .oneshot(request(
                    "POST",
                    "/api/v3/chat-invitations/redeem",
                    &own,
                    redeem,
                ))
                .await
                .unwrap();
            assert_eq!(answer.status() == StatusCode::OK, joins);
            assert_eq!(
                app.store.shared_is_participant(sid, user).await.unwrap(),
                joins
            );
        }
        for visitors in [true, false, true] {
            let value = json!({"visitor_access":visitors});
            crate::runtime_tests::set_member_access(&app, AGENT, value).await;
            for (user, stays) in [(&guest, visitors), (&person, true)] {
                let access = shared_chat::live_access(&app.store, user, sid, AGENT).await;
                assert_eq!(access.unwrap().admitted(), stays);
            }
        }
    }
    #[tokio::test]
    async fn archived_sessions_deny_new_admissions_without_consuming_invites() {
        let (_root, app) = crate::runtime_tests::fixture().await;
        let owner = active_user(&app, "archived-owner").await;
        let guest = active_user(&app, "archived-guest").await;
        let owner_store = app.store.for_user(&owner).await.unwrap();
        set_policy(
            &app,
            shared_chat::SharedChatPolicy {
                shareable: true,
                admin_join: true,
                admin_view: true,
                ..Default::default()
            },
        )
        .await;
        let guest_cookie = cookie(&app, &guest).await;
        let admin_cookie = cookie(&app, "admin").await;
        let router = crate::router(app.clone());
        for status in ["archived", "deleted"] {
            let sid = format!("archive-{status}");
            owner_store.put(&format!("session:{sid}"),&json!({"id":sid,"agent_id":"shared_default","title":"Archived","status":status})).await.unwrap();
            app.store
                .register_shared_session(&owner, &sid, "shared_default")
                .await
                .unwrap();
            let invitation = app
                .store
                .shared_invite_issue(&sid, &owner, &NewLink::one_person("archived-invite", 3600))
                .await
                .unwrap();
            let response = router
                .clone()
                .oneshot(request(
                    "POST",
                    "/api/v3/chat-invitations/redeem",
                    &guest_cookie,
                    json!({"token":invitation["token"],"client_request_id":"redeem-archived"}),
                ))
                .await
                .unwrap();
            assert_eq!(response.status(), StatusCode::NOT_FOUND);
            assert!(!app.store.shared_is_participant(&sid, &guest).await.unwrap());
            assert_eq!(
                app.store
                    .shared_invite_session_for(invitation["token"].as_str().unwrap(), &guest)
                    .await
                    .unwrap()
                    .map(|link| link.session_id),
                Some(sid.clone())
            );
            let response = router
                .clone()
                .oneshot(request(
                    "POST",
                    &format!("/api/v3/sessions/{sid}/join"),
                    &admin_cookie,
                    json!({}),
                ))
                .await
                .unwrap();
            assert_eq!(response.status(), StatusCode::NOT_FOUND);
            assert!(!app
                .store
                .shared_is_participant(&sid, "admin")
                .await
                .unwrap());
        }
        let response = router
            .oneshot(request(
                "GET",
                "/api/v3/agents/shared_default/shared-sessions",
                &admin_cookie,
                json!({}),
            ))
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        assert!(body(response).await["sessions"]
            .as_array()
            .unwrap()
            .is_empty());
    }
    #[tokio::test]
    async fn authenticated_invitee_retains_actor_and_one_canonical_history() {
        let (_root, app) = crate::runtime_tests::fixture().await;
        let alice = active_user(&app, "shared-alice").await;
        app.store
            .put(
                "session:shared-http",
                &json!({"id":"shared-http","agent_id":"shared_default","title":"Canonical"}),
            )
            .await
            .unwrap();
        app.store
            .register_shared_session("admin", "shared-http", "shared_default")
            .await
            .unwrap();
        set_policy(
            &app,
            shared_chat::SharedChatPolicy {
                shareable: true,
                ..Default::default()
            },
        )
        .await;
        let admin_cookie = cookie(&app, "admin").await;
        let alice_cookie = cookie(&app, &alice).await;
        let router = crate::router(app.clone());
        let response = router
            .clone()
            .oneshot(request(
                "POST",
                "/api/v3/sessions/shared-http/invitations",
                &admin_cookie,
                json!({"client_request_id":"issue","expires_in":86400}),
            ))
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        let invitation = body(response).await;
        for _ in 0..2 {
            let response = router
                .clone()
                .oneshot(request(
                    "POST",
                    "/api/v3/chat-invitations/redeem",
                    &alice_cookie,
                    json!({"client_request_id":"redeem","token":invitation["token"]}),
                ))
                .await
                .unwrap();
            assert_eq!(response.status(), StatusCode::OK);
        }
        assert!(app
            .store
            .for_user(&alice)
            .await
            .unwrap()
            .get("session:shared-http")
            .await
            .unwrap()
            .is_none());
        let response = router
            .clone()
            .oneshot(request(
                "GET",
                "/api/v3/sessions/shared-http/sharing",
                &alice_cookie,
                json!({}),
            ))
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        let sharing = body(response).await;
        assert_eq!(sharing["access"]["can_send"], true);
        assert_eq!(sharing["access"]["can_invite"], false);
        let response = router
            .clone()
            .oneshot(request(
                "POST",
                "/api/v3/sessions/shared-http/invitations",
                &alice_cookie,
                json!({"client_request_id":"alice-issue"}),
            ))
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::FORBIDDEN);
        let invitations = app.store.shared_invites("shared-http", None).await.unwrap();
        assert!(!invitations.iter().any(|v| v["issuer_id"] == alice));
        // Nobody turns off a link of someone else but the owner.
        let response = router
            .oneshot(request(
                "DELETE",
                &format!(
                    "/api/v3/sessions/shared-http/invitations/{}",
                    invitation["id"].as_str().unwrap()
                ),
                &alice_cookie,
                json!({}),
            ))
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::FORBIDDEN);
        let (messages, _) = app.store.chat_snapshot("shared-http").await.unwrap();
        assert_eq!(messages.len(), 1);
        let scoped = shared_chat::scope(
            {
                let mut scoped = app.clone();
                scoped.store = app.store.for_user(&alice).await.unwrap();
                scoped
            },
            "shared-http",
        )
        .await
        .unwrap();
        assert_eq!(scoped.store.current_user_id(), "admin");
        assert_eq!(shared_chat::actor(&scoped), alice);
    }
    #[tokio::test]
    async fn staff_view_and_join_are_independent_and_revoked_membership_denies() {
        let (_root, app) = crate::runtime_tests::fixture().await;
        let alice = active_user(&app, "shared-owner").await;
        let owner = app.store.for_user(&alice).await.unwrap();
        owner
            .put(
                "session:staff-chat",
                &json!({"id":"staff-chat","agent_id":"shared_default"}),
            )
            .await
            .unwrap();
        app.store
            .register_shared_session(&alice, "staff-chat", "shared_default")
            .await
            .unwrap();
        assert!(shared_chat::resolve(&app, "staff-chat", "admin")
            .await
            .is_err());
        set_policy(
            &app,
            shared_chat::SharedChatPolicy {
                admin_view: true,
                admin_join: true,
                ..Default::default()
            },
        )
        .await;
        // Old global switches cannot change the pinned privacy of an existing conversation.
        assert!(shared_chat::resolve(&app, "staff-chat", "admin")
            .await
            .is_err());
        owner.put("session:staff-chat",&json!({"id":"staff-chat","agent_id":"shared_default","status":"active","conversation_privacy":"operator_reviewable"})).await.unwrap();
        assert_eq!(
            shared_chat::resolve(&app, "staff-chat", "admin")
                .await
                .unwrap()
                .kind,
            shared_chat::AccessKind::Observer
        );
        let scoped = app.clone();
        assert!(join(Extension(scoped.clone()), Path("staff-chat".into()))
            .await
            .is_ok());
        // Joining permits only the dedicated human-reply route, never participant controls.
        assert_eq!(
            shared_chat::resolve(&app, "staff-chat", "admin")
                .await
                .unwrap()
                .kind,
            shared_chat::AccessKind::Observer
        );
        let reply = json!({"text":"Operator response","client_message_id":"operator-once"});
        let _ = operator_reply(
            Extension(scoped.clone()),
            Path("staff-chat".into()),
            Json(reply.clone()),
        )
        .await
        .unwrap();
        let _ = operator_reply(Extension(scoped), Path("staff-chat".into()), Json(reply))
            .await
            .unwrap();
        let (messages, _) = owner.chat_snapshot("staff-chat").await.unwrap();
        assert_eq!(
            messages
                .iter()
                .filter(|m| m["content"] == "Operator response")
                .count(),
            1
        );
        let bob = active_user(&app, "shared-revoked").await;
        app.store.shared_join("staff-chat", &bob).await.unwrap();
        // Someone who joined is in only while the agent allows sharing; staff always are.
        assert!(shared_chat::resolve(&app, "staff-chat", &bob)
            .await
            .is_err());
        crate::runtime_tests::share_chats(&app, true).await;
        assert!(shared_chat::resolve(&app, "staff-chat", &bob).await.is_ok());
        assert!(shared_chat::resolve(&app, "staff-chat", "admin")
            .await
            .is_ok());
        app.store
            .set_agent_membership(
                &bob,
                "shared_default",
                crate::access::Relationship::Revoked,
                0,
            )
            .await
            .unwrap();
        assert!(shared_chat::resolve(&app, "staff-chat", &bob)
            .await
            .is_err());
        let revision = app.store.account_by_id(&alice).await.unwrap().unwrap()["access_revision"]
            .as_u64()
            .unwrap();
        app.store
            .update_account_access(
                &alice,
                revision,
                crate::access::AccountStatus::Suspended,
                "free",
            )
            .await
            .unwrap();
        assert!(shared_chat::resolve(&app, "staff-chat", &alice)
            .await
            .is_err());
    }
    #[tokio::test]
    async fn help_lifecycle_is_idempotent_and_metadata_events_are_staged() {
        let (_root, app) = crate::runtime_tests::fixture().await;
        app.store
            .put(
                "session:help-chat",
                &json!({"id":"help-chat","agent_id":"shared_default"}),
            )
            .await
            .unwrap();
        let first = app
            .store
            .shared_help_request("help-chat", "requester", "first", None)
            .await
            .unwrap();
        let duplicate = app
            .store
            .shared_help_request("help-chat", "requester", "second", None)
            .await
            .unwrap();
        assert_eq!(first, duplicate);
        let cancelled = app
            .store
            .shared_help_finish("help-chat", "cancelled", "admin")
            .await
            .unwrap();
        assert_eq!(cancelled["status"], "cancelled");
        assert_eq!(
            app.store
                .shared_help_finish("help-chat", "cancelled", "admin")
                .await
                .unwrap(),
            cancelled
        );
        let next = app
            .store
            .shared_help_request("help-chat", "admin", "third", Some("run-1"))
            .await
            .unwrap();
        assert_ne!(next["id"], first["id"]);
        app.store
            .shared_help_finish("help-chat", "resolved", "admin")
            .await
            .unwrap();
        // The agent is told only about the request it made itself.
        let notices = app
            .store
            .list("background_notice:help-chat:")
            .await
            .unwrap();
        assert_eq!(notices.len(), 1);
        assert_eq!(notices[0]["asked_by_run"], "run-1");
        assert_eq!(notices[0]["status"], "resolved");
        let types = sqlx::query_scalar::<_, String>(
            "SELECT type FROM notification_stage WHERE session_id='help-chat' ORDER BY source_seq",
        )
        .fetch_all(&app.store.pool)
        .await
        .unwrap();
        assert_eq!(
            types,
            vec![
                "session.help_requested",
                "session.help_cancelled",
                "session.help_requested",
                "session.help_resolved"
            ]
        );
        let actors = sqlx::query_scalar::<_, String>(
            "SELECT actor FROM notification_stage WHERE session_id='help-chat' ORDER BY source_seq",
        )
        .fetch_all(&app.store.pool)
        .await
        .unwrap();
        assert_eq!(actors, vec!["requester", "admin", "admin", "admin"]);
    }
    #[tokio::test]
    /// #432: when an agent's owner is restricted, a participant of one of its shared chats is
    /// refused (the blocked access is never turned back into a caller), and served again once
    /// the owner is reactivated.
    async fn a_restricted_owners_shared_chat_refuses_its_participants() {
        let (_root, app) = crate::runtime_tests::fixture().await;
        let owner = active_user(&app, "restricted-owner").await;
        let guest = active_user(&app, "restricted-participant").await;
        let axum::Json(created) = crate::agents_api::create_agent(
            crate::State(app.clone()),
            axum::Extension(json!({"_user_id":owner})),
            axum::Json(crate::agents_api::NewAgent {
                client_request_id: "restricted-agent".into(),
                name: "Restricted test agent".into(),
                description: None,
            }),
        )
        .await
        .unwrap();
        let agent = created["id"].as_str().unwrap().to_owned();
        let store = app.store.for_user(&owner).await.unwrap();
        store
            .put(
                "session:restricted-chat",
                &json!({"id":"restricted-chat","agent_id":agent}),
            )
            .await
            .unwrap();
        app.store
            .register_shared_session(&owner, "restricted-chat", &agent)
            .await
            .unwrap();
        allow_sharing(&app, &agent).await;
        app.store
            .shared_join("restricted-chat", &guest)
            .await
            .unwrap();
        let access = |status| {
            let app = app.clone();
            let (owner, guest, agent) = (owner.clone(), guest.clone(), agent.clone());
            async move {
                let revision = app.store.account_by_id(&owner).await.unwrap().unwrap()
                    ["access_revision"]
                    .as_u64()
                    .unwrap();
                app.store
                    .update_account_access(&owner, revision, status, "free")
                    .await
                    .unwrap();
                shared_chat::live_access(&app.store, &guest, "restricted-chat", &agent)
                    .await
                    .unwrap()
            }
        };
        let before = access(crate::access::AccountStatus::Active).await;
        assert!(before.blocked.is_none());
        let refused = access(crate::access::AccountStatus::Suspended).await;
        assert!(refused.blocked.is_some());
        assert!(!refused.admitted());
        assert_eq!(refused.relationship, crate::access::Relationship::Revoked);
        let back = access(crate::access::AccountStatus::Active).await;
        assert!(back.blocked.is_none());
        assert_eq!(back.admitted(), before.admitted());
    }
    // The session list skips the caller's own archived sessions named in the shared directory
    // without opening them, lists each session once, and still lists one another owner shared.
    #[tokio::test]
    async fn session_list_keeps_shared_rows_and_skips_own_hidden_ones() {
        let (_root, app) = crate::runtime_tests::fixture().await;
        let alice = active_user(&app, "list-alice").await;
        let shared = crate::runtime_tests::conversation(&app).await;
        crate::runtime_tests::queued(&app, &shared).await;
        let archived = crate::runtime_tests::conversation(&app).await;
        crate::runtime_tests::queued(&app, &archived).await;
        let mut doc = app
            .store
            .get(&format!("session:{archived}"))
            .await
            .unwrap()
            .unwrap();
        doc["status"] = json!("archived");
        app.store
            .put(&format!("session:{archived}"), &doc)
            .await
            .unwrap();
        crate::runtime_tests::share_chats(&app, true).await;
        app.store.shared_join(&shared, &alice).await.unwrap();
        let router = crate::router(app.clone());
        let list = |cookie: String, status: &'static str| {
            let router = router.clone();
            async move {
                let url = format!("/api/v3/sessions?status={status}");
                let response = router
                    .oneshot(request("GET", &url, &cookie, Value::Null))
                    .await
                    .unwrap();
                assert_eq!(response.status(), StatusCode::OK);
                body(response).await["sessions"].as_array().unwrap().clone()
            }
        };
        let count = |rows: &[Value], sid: &str| rows.iter().filter(|s| s["id"] == sid).count();
        let admin = cookie(&app, "admin").await;
        let active = list(admin.clone(), "active").await;
        assert_eq!(count(&active, &shared), 1);
        assert_eq!(count(&active, &archived), 0);
        let archived_rows = list(admin, "archived").await;
        assert_eq!(count(&archived_rows, &archived), 1);
        assert_eq!(count(&archived_rows, &shared), 0);
        let for_alice = list(cookie(&app, &alice).await, "active").await;
        let row = for_alice
            .iter()
            .find(|s| s["id"] == shared.as_str())
            .unwrap();
        assert_eq!(row["shared"], true);
        assert_eq!(row["owner_id"], "admin");
    }
    /// A chat of the administrator whose agent allows sharing.
    async fn shareable_chat(app: &App) -> String {
        let sid = crate::runtime_tests::conversation(app).await;
        app.store
            .register_shared_session("admin", &sid, "shared_default")
            .await
            .unwrap();
        crate::runtime_tests::share_chats(app, true).await;
        sid
    }
    async fn invite(app: &App, sid: &str, name: &str) -> String {
        app.store
            .shared_invite_issue(sid, "admin", &NewLink::one_person(name, 3600))
            .await
            .unwrap()["token"]
            .as_str()
            .unwrap()
            .to_owned()
    }
    /// One request signed in as `user`: the status and the answer.
    async fn ask(
        app: &App,
        user: &str,
        method: &str,
        url: &str,
        content: Value,
    ) -> (StatusCode, Value) {
        let cookie = cookie(app, user).await;
        let response = crate::router(app.clone())
            .oneshot(request(method, &format!("/api/v3{url}"), &cookie, content))
            .await
            .unwrap();
        let status = response.status();
        (status, body(response).await)
    }
    async fn redeem_as(app: &App, user: &str, token: &str) -> StatusCode {
        let content = json!({"token":token,"client_request_id":"redeem"});
        ask(app, user, "POST", "/chat-invitations/redeem", content)
            .await
            .0
    }
    async fn take_out(app: &App, caller: &str, sid: &str, person: &str) -> (StatusCode, Value) {
        let url = format!("/sessions/{sid}/people/{person}");
        ask(app, caller, "DELETE", &url, Value::Null).await
    }
    /// How many transcript lines of the chat say exactly `text`.
    async fn lines(store: &Store, sid: &str, text: &str) -> usize {
        let (messages, _) = store.chat_snapshot(sid).await.unwrap();
        messages.iter().filter(|m| m["content"] == text).count()
    }
    async fn record(store: &Store, sid: &str) -> Value {
        super::record(store, sid).await.ok().unwrap()
    }
    /// Every join, leave and removal writes one line, a repeat none; only the owner takes
    /// someone else out, nobody the owner; an old link never lets anyone back in.
    #[tokio::test]
    async fn people_come_and_go_with_a_line_each_and_need_a_new_invitation() {
        let (_root, app) = crate::runtime_tests::fixture().await;
        let bob = active_user(&app, "people-bob").await;
        let eve = active_user(&app, "people-eve").await;
        let outsider = active_user(&app, "people-outsider").await;
        let sid = shareable_chat(&app).await;
        let name = shown_name(&app.store, &bob).await.unwrap();
        let (joined, left, removed) = (
            format!("{name} joined this chat"),
            format!("{name} left this chat"),
            format!("{name} was removed from this chat"),
        );

        let first = invite(&app, &sid, "first").await;
        for _ in 0..2 {
            assert_eq!(redeem_as(&app, &bob, &first).await, StatusCode::OK);
        }
        assert_eq!(lines(&app.store, &sid, &joined).await, 1);
        // The owner opening their own link leaves it for the person it is for.
        let second = invite(&app, &sid, "second").await;
        assert_eq!(redeem_as(&app, "admin", &second).await, StatusCode::OK);
        assert_eq!(redeem_as(&app, &eve, &second).await, StatusCode::OK);

        for (caller, person, status) in [
            (&bob, &eve, StatusCode::FORBIDDEN),
            (&outsider, &bob, StatusCode::NOT_FOUND),
            (
                &"admin".to_owned(),
                &"admin".to_owned(),
                StatusCode::BAD_REQUEST,
            ),
            (&"admin".to_owned(), &outsider, StatusCode::NOT_FOUND),
        ] {
            assert_eq!(take_out(&app, caller, &sid, person).await.0, status);
        }

        // Leaving works while the agent allows no sharing.
        crate::runtime_tests::share_chats(&app, false).await;
        for removed in [true, false] {
            let (status, answer) = take_out(&app, &bob, &sid, &bob).await;
            assert_eq!(
                (status, answer),
                (StatusCode::OK, json!({"removed":removed}))
            );
        }
        crate::runtime_tests::share_chats(&app, true).await;
        assert_eq!(lines(&app.store, &sid, &left).await, 1);
        assert_eq!(redeem_as(&app, &bob, &first).await, StatusCode::NOT_FOUND);
        assert!(!app.store.shared_is_participant(&sid, &bob).await.unwrap());

        let third = invite(&app, &sid, "third").await;
        assert_eq!(redeem_as(&app, &bob, &third).await, StatusCode::OK);
        assert_eq!(lines(&app.store, &sid, &joined).await, 2);
        // Removed by the owner: the invitations still open go with them.
        let open = invite(&app, &sid, "open").await;
        let (status, answer) = take_out(&app, "admin", &sid, &bob).await;
        assert_eq!((status, answer), (StatusCode::OK, json!({"removed":true})));
        assert_eq!(lines(&app.store, &sid, &removed).await, 1);
        assert_eq!(redeem_as(&app, &bob, &open).await, StatusCode::NOT_FOUND);
        assert!(shared_chat::resolve(&app, &sid, &bob).await.is_err());
        assert!(shared_chat::resolve(&app, &sid, &eve).await.is_ok());
        let session = record(&app.store, &sid).await;
        assert!(!chat_people::is_joined(&session, &bob));
        assert!(chat_people::is_joined(&session, &eve));
    }
    /// Someone taken out loses their unfinished run and their queued messages, also when an
    /// earlier attempt was cut short after their access went; everyone else's stay.
    #[tokio::test]
    async fn the_work_of_someone_taken_out_stops_and_others_work_stays() {
        let (_root, app) = crate::runtime_tests::fixture().await;
        let bob = active_user(&app, "work-bob").await;
        let eve = active_user(&app, "work-eve").await;
        let sid = shareable_chat(&app).await;
        let bobs = crate::runtime_tests::queued(&app, &sid).await;
        for (user, name) in [(&bob, "bob"), (&eve, "eve")] {
            let token = invite(&app, &sid, name).await;
            assert_eq!(redeem_as(&app, user, &token).await, StatusCode::OK);
        }
        let mut run = app.run(&bobs).await.unwrap();
        run["requester_user_id"] = json!(bob);
        app.store.put(&format!("run:{bobs}"), &run).await.unwrap();
        run["id"] = json!(crate::uuid());
        run["requester_user_id"] = json!("admin");
        let owners = run["id"].as_str().unwrap().to_owned();
        app.store.put(&format!("run:{owners}"), &run).await.unwrap();
        for (id, run) in [("task-bob", &bobs), ("task-owner", &owners)] {
            let task = json!({"id":id,"user_id":"admin","session_id":sid,"run_id":run,
                "agent_id":"shared_default","status":"running","revision":0});
            assert!(app.store.background_cas(&task, None).await.unwrap());
        }
        let item = |rid: &str, author: &str| json!({"message":{"role":"user","content":"later","run_id":rid,"author_id":author},"docs":[]});
        let mut session = record(&app.store, &sid).await;
        session["message_queue"] = json!([item("queued-bob", &bob), item("queued-eve", &eve)]);
        app.store
            .put(&format!("session:{sid}"), &session)
            .await
            .unwrap();

        assert!(app.store.shared_leave(&sid, &bob, true).await.unwrap());
        let (status, answer) = take_out(&app, "admin", &sid, &bob).await;
        assert_eq!((status, answer), (StatusCode::OK, json!({"removed":true})));
        assert_eq!(app.run(&bobs).await.unwrap()["status"], "cancelled");
        assert_eq!(app.run(&owners).await.unwrap()["status"], "queued");
        for (id, status) in [("task-bob", "cancelled"), ("task-owner", "running")] {
            let task = app.store.background_get(id).await.unwrap().unwrap();
            assert_eq!(task["status"], status, "{id}");
        }
        let session = record(&app.store, &sid).await;
        let queue = session["message_queue"].as_array().unwrap();
        assert_eq!(queue.len(), 1);
        assert_eq!(queue[0]["message"]["author_id"], eve);
        let meta = app.store.get("message_meta:queued-bob").await.unwrap();
        assert_eq!(meta.unwrap()["context_eligible"], false);
    }
    /// Staff of the agent are announced when they come in, leave by the same route and are
    /// announced again when they come back.
    #[tokio::test]
    async fn staff_come_and_go_with_a_line_each() {
        let (_root, app) = crate::runtime_tests::fixture().await;
        let alice = active_user(&app, "staff-line-owner").await;
        let owner = app.store.for_user(&alice).await.unwrap();
        let sid = "staff-lines";
        owner
            .put(
                &format!("session:{sid}"),
                &json!({"id":sid,"agent_id":"shared_default","status":"active",
                    "conversation_privacy":"operator_reviewable"}),
            )
            .await
            .unwrap();
        app.store
            .register_shared_session(&alice, sid, "shared_default")
            .await
            .unwrap();
        for _ in 0..2 {
            assert!(join(Extension(app.clone()), Path(sid.into())).await.is_ok());
        }
        let session = record(&owner, sid).await;
        let (name, role) = chat_people::speaker(&session, "admin").unwrap();
        assert_eq!(role, chat_people::STAFF);
        let joined = format!("{name} joined this chat");
        assert_eq!(lines(&owner, sid, &joined).await, 1);
        assert_eq!(
            take_out(&app, "admin", sid, "admin").await.0,
            StatusCode::OK
        );
        let session = record(&owner, sid).await;
        assert!(session["operator_joined"].get("admin").is_none());
        assert!(!chat_people::others_involved(&session));
        assert!(join(Extension(app.clone()), Path(sid.into())).await.is_ok());
        assert_eq!(lines(&owner, sid, &joined).await, 2);
    }
    /// The counts an owner sees before turning sharing off name nobody and are for staff only.
    #[tokio::test]
    async fn staff_alone_read_how_many_people_joined() {
        let (_root, app) = crate::runtime_tests::fixture().await;
        let bob = active_user(&app, "count-bob").await;
        let eve = active_user(&app, "count-eve").await;
        let one = shareable_chat(&app).await;
        let two = shareable_chat(&app).await;
        for (sid, user) in [(&one, &bob), (&one, &eve), (&two, &bob)] {
            app.store.shared_join(sid, user).await.unwrap();
        }
        let url = "/agents/shared_default/shared-people";
        assert_eq!(
            ask(&app, "admin", "GET", url, Value::Null).await,
            (StatusCode::OK, json!({"people":2,"chats":2}))
        );
        assert_eq!(
            ask(&app, &bob, "GET", url, Value::Null).await.0,
            StatusCode::NOT_FOUND
        );
    }
    /// People who joined before the chat kept its own record of them are added to it once,
    /// without a line.
    #[tokio::test]
    async fn earlier_joins_are_recorded_once_without_a_line() {
        let (_root, app) = crate::runtime_tests::fixture().await;
        let bob = active_user(&app, "older-bob").await;
        let sid = shareable_chat(&app).await;
        app.store.shared_join(&sid, &bob).await.unwrap();
        app.store.delete("shared_people_backfilled").await.unwrap();
        let before = app.store.chat_snapshot(&sid).await.unwrap().0.len();
        app.store.backfill_shared_directory().await.unwrap();
        assert!(chat_people::is_joined(
            &record(&app.store, &sid).await,
            &bob
        ));
        assert_eq!(app.store.chat_snapshot(&sid).await.unwrap().0.len(), before);
        // Done once: a later start does not bring back someone recorded as gone.
        app.store
            .publish_shared_change(
                &sid,
                &bob,
                "Bob",
                chat_people::PARTICIPANT,
                "Admin",
                PersonChange::Left,
            )
            .await
            .unwrap();
        app.store.backfill_shared_directory().await.unwrap();
        assert!(!chat_people::is_joined(
            &record(&app.store, &sid).await,
            &bob
        ));
    }
    /// Makes a link through the route: the status and the answer.
    async fn make_link(
        app: &App,
        user: &str,
        sid: &str,
        name: &str,
        choices: Value,
    ) -> (StatusCode, Value) {
        let mut content = choices;
        content["client_request_id"] = json!(name);
        let url = format!("/sessions/{sid}/invitations");
        ask(app, user, "POST", &url, content).await
    }
    fn token(link: &Value) -> &str {
        link["token"].as_str().unwrap()
    }
    async fn sharing_of(app: &App, user: &str, sid: &str) -> Value {
        let url = format!("/sessions/{sid}/sharing");
        let (status, answer) = ask(app, user, "GET", &url, Value::Null).await;
        assert_eq!(status, StatusCode::OK);
        answer
    }
    /// The owner's switch for joined people inviting, at the chat's current revision.
    async fn let_invite(app: &App, sid: &str, allowed: bool) -> Value {
        let revision = sharing_of(app, "admin", sid).await["people"]["revision"].clone();
        let url = format!("/sessions/{sid}/people-invite");
        let content = json!({"allowed":allowed,"expected_revision":revision});
        let (status, answer) = ask(app, "admin", "PUT", &url, content).await;
        assert_eq!(status, StatusCode::OK);
        answer
    }
    #[tokio::test]
    async fn only_the_owner_or_allowed_people_make_links() {
        let (_root, app) = crate::runtime_tests::fixture().await;
        let bob = active_user(&app, "links-bob").await;
        let eve = active_user(&app, "links-eve").await;
        let sid = shareable_chat(&app).await;
        let (status, group) = make_link(&app, "admin", &sid, "group", json!({"max_joins":3})).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(
            (&group["max_joins"], &group["whole_history"]),
            (&json!(3), &json!(true))
        );
        let too_many = settings().group_link_max + 1;
        for choices in [
            json!({"max_joins":0}),
            json!({"max_joins":too_many}),
            json!({"expires_in":0}),
        ] {
            let refused = make_link(&app, "admin", &sid, "bad", choices).await;
            assert_eq!(refused.0, StatusCode::BAD_REQUEST);
        }
        assert_eq!(redeem_as(&app, &bob, token(&group)).await, StatusCode::OK);
        let refused = make_link(&app, &bob, &sid, "bobs", json!({})).await;
        assert_eq!(refused.0, StatusCode::FORBIDDEN);
        assert_eq!(
            make_link(&app, &eve, &sid, "eves", json!({})).await.0,
            StatusCode::NOT_FOUND
        );

        // Only the owner lets joined people invite, and only at the revision they saw.
        let switch = format!("/sessions/{sid}/people-invite");
        let stale = json!({"allowed":true,"expected_revision":0});
        for (user, status) in [
            (bob.as_str(), StatusCode::FORBIDDEN),
            ("admin", StatusCode::CONFLICT),
        ] {
            assert_eq!(
                ask(&app, user, "PUT", &switch, stale.clone()).await.0,
                status
            );
        }
        assert_eq!(let_invite(&app, &sid, true).await["allowed"], true);
        let (status, bobs) = make_link(&app, &bob, &sid, "bobs", json!({"max_joins":2})).await;
        assert_eq!(status, StatusCode::OK);

        // Bob sees, copies and turns off his own link only; the owner all of them.
        let seen = sharing_of(&app, &bob, &sid).await;
        assert_eq!(seen["access"]["can_invite"], true);
        let links = seen["invitations"].as_array().unwrap();
        assert_eq!(links.len(), 1);
        assert_eq!(
            (&links[0]["id"], &links[0]["mine"]),
            (&bobs["id"], &json!(true))
        );
        let all = sharing_of(&app, "admin", &sid).await;
        assert_eq!(all["invitations"].as_array().unwrap().len(), 2);
        assert!(!all.to_string().contains(token(&bobs)));
        let again = |link: &Value| {
            format!(
                "/sessions/{sid}/invitations/{}/link",
                link["id"].as_str().unwrap()
            )
        };
        for (user, link, status) in [
            (bob.as_str(), &bobs, StatusCode::OK),
            ("admin", &bobs, StatusCode::OK),
            (bob.as_str(), &group, StatusCode::NOT_FOUND),
            (eve.as_str(), &group, StatusCode::NOT_FOUND),
        ] {
            let (found, answer) = ask(&app, user, "POST", &again(link), json!({})).await;
            assert_eq!(found, status);
            if status == StatusCode::OK {
                assert_eq!(answer, json!({"token":link["token"]}));
            }
        }
        let off = |link: &Value| {
            format!(
                "/sessions/{sid}/invitations/{}",
                link["id"].as_str().unwrap()
            )
        };
        assert_eq!(
            ask(&app, &bob, "DELETE", &off(&group), Value::Null).await.0,
            StatusCode::FORBIDDEN
        );

        // Switched off: links made by others stop, and do not come back when it is on again.
        for allowed in [false, true] {
            let_invite(&app, &sid, allowed).await;
            assert_eq!(
                redeem_as(&app, &eve, token(&bobs)).await,
                StatusCode::NOT_FOUND
            );
        }
        assert_eq!(redeem_as(&app, &eve, token(&group)).await, StatusCode::OK);
        // Turning a link off ends it although people used it; they stay in.
        assert_eq!(
            ask(&app, "admin", "DELETE", &off(&group), Value::Null)
                .await
                .0,
            StatusCode::OK
        );
        let zoe = active_user(&app, "links-zoe").await;
        assert_eq!(
            redeem_as(&app, &zoe, token(&group)).await,
            StatusCode::NOT_FOUND
        );
        assert!(shared_chat::resolve(&app, &sid, &eve).await.is_ok());
    }
    #[tokio::test]
    async fn a_chat_has_only_so_many_open_links() {
        let (_root, app) = crate::runtime_tests::fixture().await;
        let sid = shareable_chat(&app).await;
        let most = settings().open_links_per_chat;
        for n in 0..most {
            invite(&app, &sid, &format!("open-{n}")).await;
        }
        let (status, answer) = make_link(&app, "admin", &sid, "more", json!({})).await;
        assert_eq!(status, StatusCode::CONFLICT);
        let text = format!("This chat already has {most} open links. Turn one off first.");
        assert!(answer.to_string().contains(&text), "{answer}");
    }
    /// Somebody who joined with the part from joining sees the chat from their own line on, and
    /// their links give no more than that.
    #[tokio::test]
    async fn a_link_never_gives_more_history_than_its_maker_has() {
        let (_root, app) = crate::runtime_tests::fixture().await;
        let bob = active_user(&app, "cutoff-bob").await;
        let eve = active_user(&app, "cutoff-eve").await;
        let sid = shareable_chat(&app).await;
        crate::runtime_tests::queued(&app, &sid).await;
        let choices = json!({"whole_history":false});
        let (_, from_joining) = make_link(&app, "admin", &sid, "part", choices).await;
        assert_eq!(
            redeem_as(&app, &bob, token(&from_joining)).await,
            StatusCode::OK
        );
        let line = |user: &str| {
            let name = user.to_owned();
            let store = app.store.clone();
            let sid = sid.clone();
            async move {
                let name = shown_name(&store, &name).await.unwrap();
                let (messages, _) = store.chat_snapshot(&sid).await.unwrap();
                let text = format!("{name} joined this chat");
                let row = messages
                    .iter()
                    .find(|m| m["content"] == text.as_str())
                    .unwrap();
                row["seq"].as_i64().unwrap()
            }
        };
        let cutoff = |access: &shared_chat::SessionAccess| match access.history {
            HistoryFrom::From { seq, .. } => seq,
            other => panic!("{other:?}"),
        };
        let bobs = shared_chat::resolve(&app, &sid, &bob).await.unwrap();
        assert_eq!(cutoff(&bobs), line(&bob).await);
        assert!(cutoff(&bobs) > 1);
        let owner = shared_chat::resolve(&app, &sid, "admin").await.unwrap();
        assert_eq!(owner.history, HistoryFrom::Whole);
        // A second link does not widen what somebody who is in sees.
        let whole = invite(&app, &sid, "whole").await;
        assert_eq!(redeem_as(&app, &bob, &whole).await, StatusCode::OK);
        let still = shared_chat::resolve(&app, &sid, &bob).await.unwrap();
        assert_eq!(cutoff(&still), cutoff(&bobs));

        let_invite(&app, &sid, true).await;
        let seen = sharing_of(&app, &bob, &sid).await;
        assert_eq!(seen["history_from"], true);
        assert_eq!(seen["access"]["can_give_whole_history"], false);
        let choices = json!({"whole_history":true});
        let refused = make_link(&app, &bob, &sid, "bobs", choices).await;
        assert_eq!(refused.0, StatusCode::FORBIDDEN);
        let (status, bobs_link) = make_link(&app, &bob, &sid, "bobs", json!({})).await;
        assert_eq!(
            (status, &bobs_link["whole_history"]),
            (StatusCode::OK, &json!(false))
        );
        // Checked again when it is used, whatever its row says.
        for (whole, answer) in [(true, StatusCode::NOT_FOUND), (false, StatusCode::OK)] {
            sqlx::query("UPDATE shared_invitations SET whole_history=? WHERE issuer_id=?")
                .bind(whole)
                .bind(&bob)
                .execute(&app.store.app_pool)
                .await
                .unwrap();
            assert_eq!(redeem_as(&app, &eve, token(&bobs_link)).await, answer);
        }
        let eves = shared_chat::resolve(&app, &sid, &eve).await.unwrap();
        assert!(cutoff(&eves) > cutoff(&bobs));
        // Who came in stands in the People panel too, without a word of it unread.
        let seen = sharing_of(&app, &eve, &sid).await;
        assert!(seen["people"]["last_seq"].as_i64().unwrap() > 0);
        assert_eq!(seen["people"]["unread"], 0);

        // Removed and let in again for the whole chat: the cutoff is gone.
        assert_eq!(take_out(&app, "admin", &sid, &bob).await.0, StatusCode::OK);
        let fresh = invite(&app, &sid, "fresh").await;
        assert_eq!(redeem_as(&app, &bob, &fresh).await, StatusCode::OK);
        let bobs = shared_chat::resolve(&app, &sid, &bob).await.unwrap();
        assert_eq!(bobs.history, HistoryFrom::Whole);
    }
    #[tokio::test]
    async fn every_dead_link_answers_the_same() {
        let (_root, app) = crate::runtime_tests::fixture().await;
        let bob = active_user(&app, "dead-bob").await;
        let eve = active_user(&app, "dead-eve").await;
        let sid = shareable_chat(&app).await;
        let open = |answer: &(StatusCode, Value)| {
            assert_eq!(answer.0, StatusCode::NOT_FOUND);
            answer.1.clone()
        };
        let redeem = |token: String| {
            let content = json!({"token":token,"client_request_id":"dead"});
            ask(&app, &eve, "POST", "/chat-invitations/redeem", content)
        };
        let expected = open(&redeem("0".repeat(64)).await);
        assert!(expected
            .to_string()
            .contains("This link doesn't work any more"));

        let used = invite(&app, &sid, "used").await;
        assert_eq!(redeem_as(&app, &bob, &used).await, StatusCode::OK);
        let_invite(&app, &sid, true).await;
        let (_, off) = make_link(&app, "admin", &sid, "off", json!({})).await;
        let id = off["id"].as_str().unwrap();
        app.store
            .shared_invite_revoke(&sid, id, None)
            .await
            .unwrap();
        let (_, expired) = make_link(&app, "admin", &sid, "expired", json!({})).await;
        sqlx::query("UPDATE shared_invitations SET expires_at=1 WHERE id=?")
            .bind(expired["id"].as_str().unwrap())
            .execute(&app.store.app_pool)
            .await
            .unwrap();
        for token in ["short", used.as_str(), token(&off), token(&expired)] {
            assert_eq!(open(&redeem(token.to_owned()).await), expected);
        }
        // The person who made it may no longer invite, or is no longer in the chat.
        let (_, bobs) = make_link(&app, &bob, &sid, "bobs", json!({})).await;
        let bobs = token(&bobs).to_owned();
        let revision = |session: Value| session["people"]["revision"].as_u64().unwrap();
        for allowed in [false, true] {
            let now = revision(record(&app.store, &sid).await);
            let changed = app
                .store
                .set_people_invite(&sid, allowed, now)
                .await
                .unwrap();
            assert_eq!(changed, Some(now + 1));
            if !allowed {
                assert_eq!(open(&redeem(bobs.clone()).await), expected);
            }
        }
        sqlx::query("DELETE FROM shared_participants WHERE user_id=?")
            .bind(&bob)
            .execute(&app.store.app_pool)
            .await
            .unwrap();
        assert_eq!(open(&redeem(bobs).await), expected);
        // The agent stopped sharing, or the chat is archived.
        let good = invite(&app, &sid, "good").await;
        crate::runtime_tests::share_chats(&app, false).await;
        assert_eq!(open(&redeem(good.clone()).await), expected);
        crate::runtime_tests::share_chats(&app, true).await;
        let mut session = record(&app.store, &sid).await;
        let key = format!("session:{sid}");
        for (status, answer) in [
            ("archived", StatusCode::NOT_FOUND),
            ("active", StatusCode::OK),
        ] {
            session["status"] = json!(status);
            app.store.put(&key, &session).await.unwrap();
            let (found, text) = redeem(good.clone()).await;
            assert_eq!(found, answer);
            assert!(found == StatusCode::OK || text == expected);
        }
    }
    #[tokio::test]
    async fn an_invitation_admits_a_lapsed_sign_in_but_never_a_blocked_person() {
        let (_root, app) = crate::runtime_tests::fixture().await;
        let sid = shareable_chat(&app).await;
        // The agent takes no visitors.
        let raw: Vec<u8> =
            sqlx::query_scalar("SELECT metadata FROM agents WHERE id='shared_default'")
                .fetch_one(&app.store.agent_pool)
                .await
                .unwrap();
        let mut metadata = app.store.unseal(&raw).unwrap();
        metadata["member_access"] =
            json!({"visitor_access":false,"conversation_privacy":"private"});
        sqlx::query("UPDATE agents SET metadata=?,revision=revision+1 WHERE id='shared_default'")
            .bind(app.store.seal_agent(&metadata).unwrap())
            .execute(&app.store.agent_pool)
            .await
            .unwrap();
        let link = NewLink {
            max_joins: 10,
            ..NewLink::one_person("group", 3600)
        };
        let made = app
            .store
            .shared_invite_issue(&sid, "admin", &link)
            .await
            .unwrap();
        for (origin, relationship, admitted) in [
            ("app_login", "member", true),
            ("visitor", "caller", true),
            ("blocked", "revoked", false),
            // Removing somebody with an account puts them back to the ordinary Member access.
            ("removed", "caller", true),
            ("left", "revoked", false),
        ] {
            let user = active_user(&app, &format!("lapsed-{}", origin.replace('_', "-"))).await;
            let value = json!({"user_id":user,"agent_id":"shared_default","relationship":relationship,
                "agent_administrator":false,"revision":1,"origin":origin,"capability_level_id":"visitor"});
            sqlx::query("INSERT INTO agent_memberships(user_id,agent_id,value) VALUES(?,'shared_default',?)")
                .bind(&user)
                .bind(app.store.seal_agent(&value).unwrap())
                .execute(&app.store.agent_pool)
                .await
                .unwrap();
            let expected = if admitted {
                StatusCode::OK
            } else {
                StatusCode::FORBIDDEN
            };
            assert_eq!(
                redeem_as(&app, &user, token(&made)).await,
                expected,
                "{origin}"
            );
            assert_eq!(
                shared_chat::resolve(&app, &sid, &user).await.is_ok(),
                admitted,
                "{origin}"
            );
            assert_eq!(
                app.store.shared_is_participant(&sid, &user).await.unwrap(),
                admitted
            );
        }
        // Nobody who was refused took a place.
        let links = app.store.shared_invites(&sid, None).await.unwrap();
        assert_eq!(links[0]["joins"], 3);
    }
    #[tokio::test]
    async fn redeem_returns_the_agent_and_the_owner_opening_the_link_leaves_it_unused() {
        let (_root, app) = crate::runtime_tests::fixture().await;
        let bob = active_user(&app, "opens-bob").await;
        let sid = shareable_chat(&app).await;
        let opened = json!({"session_id":sid,"agent_id":"shared_default"});
        let first = invite(&app, &sid, "first").await;
        let second = invite(&app, &sid, "second").await;
        // The owner, then Bob, then Bob again with a link he does not need.
        for (user, token) in [
            ("admin", &first),
            (bob.as_str(), &first),
            (bob.as_str(), &second),
        ] {
            let content = json!({"token":token,"client_request_id":"open"});
            let answer = ask(&app, user, "POST", "/chat-invitations/redeem", content).await;
            assert_eq!(answer, (StatusCode::OK, opened.clone()));
        }
        let mut joins: Vec<i64> = app
            .store
            .shared_invites(&sid, None)
            .await
            .unwrap()
            .iter()
            .map(|link| link["joins"].as_i64().unwrap())
            .collect();
        joins.sort_unstable();
        assert_eq!(joins, [0, 1]);
        let seen = sharing_of(&app, &bob, &sid).await;
        let roles: Vec<_> = seen["participants"]
            .as_array()
            .unwrap()
            .iter()
            .map(|row| (row["role"].as_str().unwrap(), row["you"] == true))
            .collect();
        assert_eq!(roles, [("owner", false), ("joined", true)]);
        assert_eq!(seen["access"]["can_leave"], true);
        assert_eq!(seen["people"]["shown"], true);
    }
    /// An expired guest has no access row any more: the chat's own record follows at its next
    /// change, without a line.
    #[tokio::test]
    async fn a_guest_whose_account_is_gone_is_recorded_as_left() {
        let (_root, app) = crate::runtime_tests::fixture().await;
        let bob = active_user(&app, "gone-bob").await;
        let sid = shareable_chat(&app).await;
        let guest = PersonChange::Joined {
            whole_history: false,
            guest: true,
        };
        let role = chat_people::PARTICIPANT;
        app.store
            .publish_shared_change(&sid, "gone-guest", "Guest", role, "Admin", guest)
            .await
            .unwrap();
        assert!(chat_people::is_joined(
            &record(&app.store, &sid).await,
            "gone-guest"
        ));
        let link = invite(&app, &sid, "bob").await;
        assert_eq!(redeem_as(&app, &bob, &link).await, StatusCode::OK);
        let session = record(&app.store, &sid).await;
        assert!(!chat_people::is_joined(&session, "gone-guest"));
        assert!(chat_people::is_joined(&session, &bob));
        assert_eq!(lines(&app.store, &sid, "Guest left this chat").await, 0);
    }
}
