//! Browser-authenticated shared-session actions; each operation retains its actor.
use super::*;
use crate::shared_chat;
use crate::store::participation::ParticipationStoreExt;
use crate::store::shared_chat::SharedSessionAccessStoreExt;
use crate::store::shared_chat::{shown_name, PersonChange, SharedSessionStoreExt, Withdrawal};
use crate::store::StoreRootExt;
use crate::BackgroundTaskStoreExt;
use axum::Extension;
use webagent_access::chat_people;
use webagent_access_host_storage::AccessPolicyStore;
use webagent_access_host_storage::AccessRepositoryStore;
use webagent_chat_host_storage::SharedChatStore;

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Invite {
    client_request_id: String,
    expires_in: Option<u64>,
}
#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Redeem {
    token: String,
    client_request_id: String,
}
#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Help {
    client_request_id: String,
}
#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Participation {
    client_request_id: String,
    expected_revision: u64,
    active: bool,
}
fn no_access() -> ApiError {
    ApiError(StatusCode::NOT_FOUND, "Session not found".into())
}
async fn access(app: &App, sid: &str) -> Result<crate::shared_chat::SessionAccess, ApiError> {
    shared_chat::resolve(app, sid, shared_chat::actor(app))
        .await
        .map_err(|_| no_access())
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
async fn sharing(Extension(app): Extension<App>, Path(sid): Path<String>) -> Api {
    let rights = access(&app, &sid).await?;
    let store = app.store.for_user(&rights.owner_id).await?;
    let policy = shared_chat::policy(&store, &rights.agent_id).await?;
    let mut participants = store.shared_participants(&sid).await?;
    for participant in &mut participants {
        let user = participant["user_id"].as_str().unwrap();
        let profile = store.user_profile(user).await?.unwrap_or(json!({}));
        participant["display_name"] = profile.get("display_name").cloned().unwrap_or(json!(user));
    }
    let write = rights.can_write();
    Ok(Json(
        json!({"policy":policy,"participants":participants,"participation":store.participation_state(&sid).await?,
 "help":store.get(&format!("shared_help:{sid}")).await?.unwrap_or(json!({"status":"none"})),
 "invitations":if rights.is_owner(){store.shared_invites(&sid).await?}else{vec![]},
 "access":{"can_send":write,"can_control":rights.is_owner(),"can_invite":rights.is_owner()&&policy.shareable,"observer":!write}}),
    ))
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
    owner_only(&rights, "Only the chat owner can invite")?;
    let ttl = body.expires_in.unwrap_or(86400);
    if body.client_request_id.is_empty()
        || body.client_request_id.len() > 128
        || ttl == 0
        || ttl > 30 * 86400
    {
        return Err(bad("Invalid invitation expiration or request ID"));
    }
    Ok(Json(
        app.store
            .shared_invite_issue(&sid, &rights.actor_id, &body.client_request_id, ttl)
            .await?,
    ))
}
async fn revoke(Extension(app): Extension<App>, Path((sid, id)): Path<(String, String)>) -> Api {
    let _guard = app.gate.lock().await;
    let rights = access(&app, &sid).await?;
    owner_only(&rights, "Only the chat owner can revoke invitations")?;
    app.store.shared_invite_revoke(&sid, &id).await?;
    Ok(Json(json!({"revoked":true})))
}
async fn require_active_directory(app: &App, directory: &Value) -> Result<(), ApiError> {
    let owner = directory["owner_id"].as_str().ok_or_else(no_access)?;
    let sid = directory["session_id"].as_str().ok_or_else(no_access)?;
    let storage = app.store.for_user(owner).await?;
    let session = storage
        .get(&format!("session:{sid}"))
        .await?
        .ok_or_else(no_access)?;
    if session["status"] != "active" {
        return Err(no_access());
    }
    Ok(())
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
    let sid = app
        .store
        .shared_invite_session_for(&body.token, user)
        .await?
        .ok_or_else(|| bad("Invitation expired or used"))?;
    let dir = app
        .store
        .shared_directory(&sid)
        .await?
        .ok_or_else(no_access)?;
    require_active_directory(&app, &dir).await?;
    let owner = dir["owner_id"].as_str().ok_or_else(no_access)?;
    if owner == user {
        // The owner is in already: the invitation stays unused for the person it is for.
        return Ok(Json(json!({"session_id":sid})));
    }
    let agent = dir["agent_id"].as_str().unwrap();
    let live = app.store.live_access(user, agent).await?;
    if !live.agent_enabled
        || !live.principal.active()
        || (!live.admitted()
            && !shared_chat::guest_welcome(&app.store, live.principal.role, agent).await?)
        || app
            .store
            .agent_membership(user, agent)
            .await?
            .is_some_and(|v| v["relationship"] == "revoked")
    {
        return Err(no_access());
    }
    if !shared_chat::policy(&app.store, agent).await?.shareable {
        return Err(no_access());
    }
    app.store
        .refuse_test_mix(owner, user)
        .await
        .map_err(|_| bad("Invitation expired or used"))?;
    let store = app.store.for_user(owner).await?;
    let name = shown_name(&app.store, user).await?;
    let owner_name = shown_name(&app.store, owner).await?;
    let change = |change| {
        store.publish_shared_change(
            &sid,
            user,
            &name,
            chat_people::PARTICIPANT,
            &owner_name,
            change,
        )
    };
    // The chat's own record first: a crash in between leaves Auto off with nobody in, never on
    // with somebody in.
    let announced = change(PersonChange::Joined).await?;
    if app
        .store
        .shared_invite_redeem(&body.token, user)
        .await
        .is_err()
    {
        if announced {
            change(PersonChange::Left).await?;
        }
        return Err(bad("Invitation expired or used"));
    }
    resolve_help(&app, &store, &sid, user, agent).await?;
    Ok(Json(json!({"session_id":sid})))
}
async fn join(Extension(app): Extension<App>, Path(sid): Path<String>) -> Api {
    let _guard = app.gate.lock().await;
    let user = shared_chat::actor(&app);
    let rights = shared_chat::resolve(&app, &sid, user)
        .await
        .map_err(|_| no_access())?;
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
            PersonChange::Joined,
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
        .map_err(|_| no_access())?;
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
async fn participation(
    Extension(app): Extension<App>,
    Path(sid): Path<String>,
    Json(body): Json<Participation>,
) -> Api {
    if body.client_request_id.is_empty()
        || body.client_request_id.len() > 128
        || body.expected_revision >= i64::MAX as u64
    {
        return Err(bad("Invalid participation request ID or revision"));
    }
    let _guard = app.gate.lock().await;
    let rights = access(&app, &sid).await?;
    owner_only(&rights, "Only the chat owner can turn the agent on or off")?;
    let store = app.store.for_user(&rights.owner_id).await?;
    // Capture running handles before the durable cancellation changes their status.
    let running = if !body.active {
        store
            .active_runs_for(&sid)
            .await?
            .into_iter()
            .filter(|run| run["session_id"] == sid)
            .filter_map(|run| run["id"].as_str().map(str::to_owned))
            .collect::<Vec<_>>()
    } else {
        vec![]
    };
    let result = store
        .set_participation(
            &sid,
            &rights.actor_id,
            body.active,
            body.expected_revision,
            &body.client_request_id,
        )
        .await
        .map_err(|error| match error.to_string().as_str() {
            "Participation revision changed" | "Identifier reused" => {
                conflict("Participation changed or request ID reused; reload before retrying")
            }
            _ => ApiError::from(error),
        })?;
    let current = store.participation_state(&sid).await?;
    if !body.active && current["active"] == false && current["generation"] == result["generation"] {
        // The loop process also observes durable generation fences; these handles stop
        // any work local to this API process without waiting for its next boundary.
        let active = app.active.lock().await;
        for id in running {
            if let Some(cancel) = active.get(&id) {
                cancel.cancel();
            }
        }
    }
    Ok(Json(result))
}
pub fn router() -> Router<App> {
    Router::new()
        .route("/sessions/{sid}/sharing", get(sharing))
        .route(
            "/sessions/{sid}/participation",
            axum::routing::put(participation),
        )
        .route("/sessions/{sid}/invitations", post(issue))
        .route(
            "/sessions/{sid}/invitations/{id}",
            axum::routing::delete(revoke),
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
            .shared_invite_issue("mix-real", &alice, "mix-request", 3600)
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
                .shared_invite_issue(sid, "admin", &crate::uuid(), 3600)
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
                .shared_invite_issue(&sid, &owner, "archived-invite", 3600)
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
                    .unwrap(),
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
        let invitations = app.store.shared_invites("shared-http").await.unwrap();
        assert!(!invitations.iter().any(|v| v["issuer_id"] == alice));
        // Only the owner revokes invitations.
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
    #[tokio::test]
    async fn the_owners_toggle_persists_and_retries_while_participants_and_observers_cannot() {
        let (_root, app) = crate::runtime_tests::fixture().await;
        let alice = active_user(&app, "participation-alice").await;
        app.store
            .put(
                "session:participation-http",
                &json!({"id":"participation-http","agent_id":"shared_default"}),
            )
            .await
            .unwrap();
        app.store
            .register_shared_session("admin", "participation-http", "shared_default")
            .await
            .unwrap();
        crate::runtime_tests::share_chats(&app, true).await;
        app.store
            .shared_join("participation-http", &alice)
            .await
            .unwrap();
        let alice_cookie = cookie(&app, &alice).await;
        let admin_cookie = cookie(&app, "admin").await;
        let router = crate::router(app.clone());
        let toggle = json!({"client_request_id":"off","expected_revision":0,"active":false});
        let response = router
            .clone()
            .oneshot(request(
                "PUT",
                "/api/v3/sessions/participation-http/participation",
                &alice_cookie,
                toggle.clone(),
            ))
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::FORBIDDEN);
        let response = router
            .clone()
            .oneshot(request(
                "PUT",
                "/api/v3/sessions/participation-http/participation",
                &admin_cookie,
                toggle.clone(),
            ))
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        let first = body(response).await;
        assert_eq!(first["active"], false);
        assert_eq!(first["revision"], 1);
        assert_eq!(first["actor_id"], "admin");
        let response = router
            .clone()
            .oneshot(request(
                "PUT",
                "/api/v3/sessions/participation-http/participation",
                &admin_cookie,
                toggle,
            ))
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(body(response).await, first);
        let response = router
            .clone()
            .oneshot(request(
                "PUT",
                "/api/v3/sessions/participation-http/participation",
                &admin_cookie,
                json!({"client_request_id":"stale","expected_revision":0,"active":true}),
            ))
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::CONFLICT);
        let response = router
            .clone()
            .oneshot(request(
                "PUT",
                "/api/v3/sessions/participation-http/participation",
                &admin_cookie,
                json!({"client_request_id":"off","expected_revision":1,"active":true}),
            ))
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::CONFLICT);
        let response=router.clone().oneshot(request("PUT","/api/v3/sessions/participation-http/participation",&admin_cookie,json!({"client_request_id":"bad","expected_revision":1,"active":true,"unexpected":true}))).await.unwrap();
        assert_eq!(response.status(), StatusCode::UNPROCESSABLE_ENTITY);
        let response = router
            .clone()
            .oneshot(request(
                "POST",
                "/api/v3/sessions/participation-http/messages",
                &alice_cookie,
                json!({"client_message_id":"human-one","text":"INACTIVE_HTTP_SENTINEL"}),
            ))
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::ACCEPTED);
        let sent = body(response).await;
        assert!(sent["run_id"].is_null());
        assert!(app
            .store
            .recent_runs(Some("participation-http"))
            .await
            .unwrap()
            .is_empty());
        let response = router
            .clone()
            .oneshot(request(
                "GET",
                "/api/v3/sessions/participation-http",
                &alice_cookie,
                json!({}),
            ))
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        let snapshot = body(response).await;
        assert!(snapshot["messages"]
            .as_array()
            .unwrap()
            .iter()
            .any(|row| row["content"] == "INACTIVE_HTTP_SENTINEL" && row["author_id"] == alice));
        let response = router
            .clone()
            .oneshot(request(
                "PUT",
                "/api/v3/sessions/participation-http/participation",
                &admin_cookie,
                json!({"client_request_id":"on","expected_revision":1,"active":true}),
            ))
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(body(response).await["revision"], 2);
        assert!(app
            .store
            .recent_runs(Some("participation-http"))
            .await
            .unwrap()
            .is_empty());
        // A staff observer can view a different owner's chat but cannot toggle it.
        app.store
            .set_agent_membership(
                &alice,
                "shared_default",
                crate::access::Relationship::Caller,
                0,
            )
            .await
            .unwrap();
        let owner = app.store.for_user(&alice).await.unwrap();
        owner
            .put(
                "session:observed-participation",
                &json!({"id":"observed-participation","agent_id":"shared_default","status":"active","conversation_privacy":"operator_reviewable"}),
            )
            .await
            .unwrap();
        app.store
            .register_shared_session(&alice, "observed-participation", "shared_default")
            .await
            .unwrap();
        set_policy(
            &app,
            shared_chat::SharedChatPolicy {
                admin_view: true,
                ..Default::default()
            },
        )
        .await;
        let response = router
            .oneshot(request(
                "PUT",
                "/api/v3/sessions/observed-participation/participation",
                &admin_cookie,
                json!({"client_request_id":"observer-off","expected_revision":0,"active":false}),
            ))
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::FORBIDDEN);
        assert_eq!(
            owner
                .participation_state("observed-participation")
                .await
                .unwrap()["active"],
            true
        );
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
            .shared_invite_issue(sid, "admin", name, 3600)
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
        store.get(&format!("session:{sid}")).await.unwrap().unwrap()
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
        assert_eq!(redeem_as(&app, &bob, &first).await, StatusCode::BAD_REQUEST);
        assert!(!app.store.shared_is_participant(&sid, &bob).await.unwrap());

        let third = invite(&app, &sid, "third").await;
        assert_eq!(redeem_as(&app, &bob, &third).await, StatusCode::OK);
        assert_eq!(lines(&app.store, &sid, &joined).await, 2);
        // Removed by the owner: the invitations still open go with them.
        let open = invite(&app, &sid, "open").await;
        let (status, answer) = take_out(&app, "admin", &sid, &bob).await;
        assert_eq!((status, answer), (StatusCode::OK, json!({"removed":true})));
        assert_eq!(lines(&app.store, &sid, &removed).await, 1);
        assert_eq!(redeem_as(&app, &bob, &open).await, StatusCode::BAD_REQUEST);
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
}
