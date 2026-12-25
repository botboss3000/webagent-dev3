//! Agent Operator roster endpoints; app role never grants tenant authority.
use super::*;
use crate::store::session::ChatSessionStoreExt;
use crate::store::StoreRootExt;
use axum::Extension;
use serde_json::Map;
use sqlx::Row;
use std::collections::{BTreeMap, HashSet};
use webagent_access_host_storage::AccessPolicyStore;
use webagent_access_host_storage::AccessRepositoryStore;
use webagent_access_host_storage::CapabilityStore;
async fn operator(app: &App, identity: &Value, agent: &str) -> Result<Store, ApiError> {
    let actor = identity["_user_id"]
        .as_str()
        .ok_or_else(|| bad("Sign in required"))?;
    if !app
        .store
        .agent_authority(actor, agent)
        .await
        .is_ok_and(|r| r["can_manage"] == true)
    {
        return Err(ApiError(StatusCode::NOT_FOUND, "Agent not found".into()));
    }
    Ok(app.store.for_agent(agent).await?)
}
async fn read(
    State(app): State<App>,
    Extension(identity): Extension<Value>,
    Path(id): Path<String>,
    Query(query): Query<HashMap<String, String>>,
) -> Api {
    let store = operator(&app, &identity, &id).await?;
    if let Some(username) = query.get("username") {
        if username.is_empty() || username.len() > 128 {
            return Err(bad("Exact username required"));
        }
        let actor = identity["_user_id"].as_str().unwrap_or_default();
        if !lookup_allowed(&app, actor, webagent_host_core::now()).await? {
            return Err(ApiError(
                StatusCode::TOO_MANY_REQUESTS,
                "Too many usernames looked up today. Try again tomorrow.".into(),
            ));
        }
        let account = store
            .account_by_username(username)
            .await?
            .filter(|a| a["role"] != "guest")
            .ok_or_else(|| ApiError(StatusCode::NOT_FOUND, "Account not found".into()))?;
        return Ok(Json(
            json!({"user":{"user_id":account["user_id"],"username":account["username"]}}),
        ));
    }
    let offset = query
        .get("offset")
        .map(|v| v.parse::<usize>())
        .transpose()
        .map_err(|_| bad("Invalid offset"))?
        .unwrap_or(0);
    let members = store.agent_memberships(&id).await?;
    let total = members.len();
    let mut page = Vec::new();
    for mut member in members.into_iter().skip(offset).take(100) {
        let user = member["user_id"].as_str().unwrap_or("");
        let effective = store
            .access_repository()
            .resolved_membership(user, &id)
            .await?;
        member["effective_level_id"] = effective
            .as_ref()
            .map(|v| v["capability_level_id"].clone())
            .unwrap_or(Value::Null);
        member["access_origin"] = effective
            .as_ref()
            .map(|v| v["origin"].clone())
            .unwrap_or_else(|| json!("none"));
        if let Some(user) = member["user_id"].as_str().map(str::to_owned) {
            if let Some(account) = store.account_by_id(&user).await? {
                member["username"] = account["username"].clone();
                member["account_status"] = account["status"].clone();
                let (sessions, messages, profile) = activity(&app, &user, &id).await?;
                member["session_count"] = json!(sessions);
                member["message_count"] = json!(messages);
                // The member's activity with this agent only, never their sign-ins elsewhere.
                member["last_message_at"] =
                    json!(last_message_at(&app.store.for_user(&user).await?, &id).await?);
                for key in ["display_name", "source_channel"] {
                    member[key] = profile[key].clone();
                }
            }
        }
        page.push(member);
    }
    let mut pending = Vec::new();
    for (user, requested_at) in access_requests(&store, &id).await? {
        let Some(account) = store.account_by_id(&user).await? else {
            continue;
        };
        let profile = app.store.user_profile(&user).await?.unwrap_or(Value::Null);
        let revision = store
            .agent_membership(&user, &id)
            .await?
            .and_then(|membership| membership["revision"].as_u64())
            .unwrap_or(0);
        pending.push(json!({"user_id":user,"username":account["username"],
            "display_name":profile["display_name"],"requested_at":requested_at,"revision":revision}));
    }
    Ok(Json(
        json!({"members":page,"access_requests":pending,"next_offset":if offset+100<total {Some(offset+100)}else{None},
        "capability_levels":store.capability_levels(&id).await?,"owner_id":store.agent_authority(identity["_user_id"].as_str().unwrap(),&id).await?["owner_id"]}),
    ))
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct MemberUpdate {
    user_id: String,
    level_id: Option<String>,
    #[serde(default)]
    blocked: bool,
    expected_revision: u64,
}
async fn update(
    State(app): State<App>,
    Extension(identity): Extension<Value>,
    Path(id): Path<String>,
    Json(body): Json<MemberUpdate>,
) -> Api {
    let guard = app.gate.lock().await;
    let store = operator(&app, &identity, &id).await?;
    let member = store
        .access_repository()
        .manage_agent_member(
            identity["_user_id"].as_str().unwrap(),
            &body.user_id,
            &id,
            body.level_id.as_deref(),
            body.blocked,
            body.expected_revision,
        )
        .await
        .map_err(|_| {
            conflict("Membership changed or appointment rejected; reload before retrying")
        })?;
    if drop_access_request(&store, &id, &body.user_id).await? {
        let approved = !body.blocked && body.level_id.is_some();
        notify_access_decision(&app, &id, &body.user_id, approved).await?;
    }
    drop(guard);
    crate::phase3_api::stop_user_runs(
        &app,
        &body.user_id,
        Some(&id),
        "membership in this agent changed",
    )
    .await?;
    Ok(Json(json!({"member":member})))
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct LadderUpdate {
    expected_revision: u64,
    ladder: crate::capabilities::CapabilityLevels,
    #[serde(default)]
    confirm_expansion: bool,
    #[serde(default)]
    reassignments: BTreeMap<String, String>,
}
async fn ladder(
    State(app): State<App>,
    Extension(identity): Extension<Value>,
    Path(id): Path<String>,
    Json(mut body): Json<LadderUpdate>,
) -> Api {
    let _guard = app.gate.lock().await;
    let store = operator(&app, &identity, &id).await?;
    body.ladder
        .validate()
        .map_err(|_| bad("Invalid capability ladder"))?;
    let previous = store.capability_levels(&id).await?;
    body.ladder
        .check_order(&previous)
        .map_err(|error| bad(&error.to_string()))?;
    for (level_id, next) in &body.ladder.levels {
        let old = previous
            .levels
            .get(level_id)
            .map(|v| serde_json::to_value(v))
            .transpose()
            .map_err(anyhow::Error::from)?
            .unwrap_or(json!({}));
        super::ability_admin::grant_ceiling(
            &app,
            &identity,
            &serde_json::to_value(&next.ability_permissions).map_err(anyhow::Error::from)?,
            &serde_json::to_value(&next.tool_permissions).map_err(anyhow::Error::from)?,
            &old["ability_permissions"],
            &old["tool_permissions"],
            false,
        )
        .await?;
    }
    let mut tx = store
        .agent_pool
        .begin()
        .await
        .map_err(anyhow::Error::from)?;
    sqlx::query("UPDATE agents SET revision=revision WHERE id=?")
        .bind(&id)
        .execute(&mut *tx)
        .await
        .map_err(anyhow::Error::from)?;
    let raw: Vec<u8> = sqlx::query_scalar("SELECT metadata FROM agents WHERE id=?")
        .bind(&id)
        .fetch_one(&mut *tx)
        .await
        .map_err(anyhow::Error::from)?;
    let mut metadata = store.unseal_agent(&raw)?;
    let before = crate::capabilities::CapabilityLevels::from_metadata(&metadata)?;
    if before.revision != body.expected_revision || body.ladder.revision != body.expected_revision {
        return Err(conflict("Capability ladder changed"));
    }
    let actor = identity["_user_id"].as_str().unwrap();
    let owner = metadata["owner_id"]
        .as_str()
        .unwrap_or(if id == "shared_default" { "admin" } else { "" });
    let actor_blob: Option<Vec<u8>> =
        sqlx::query_scalar("SELECT value FROM agent_memberships WHERE user_id=? AND agent_id=?")
            .bind(actor)
            .bind(&id)
            .fetch_optional(&mut *tx)
            .await
            .map_err(anyhow::Error::from)?;
    if actor != owner
        && !actor_blob
            .as_ref()
            .map(|b| store.unseal_agent(b))
            .transpose()?
            .is_some_and(|v| v["relationship"] == "member" && v["agent_administrator"] == true)
    {
        return Err(ApiError(
            StatusCode::FORBIDDEN,
            "Agent Operator required".into(),
        ));
    }
    let expansion = before.order != body.ladder.order
        && before
            .order
            .iter()
            .filter(|level| body.ladder.levels.contains_key(*level))
            .any(|level| {
                let old = before.effective(level).ok();
                let next = body.ladder.effective(level).ok();
                old.zip(next).is_some_and(|(a, b)| a != b)
            });
    if expansion && !body.confirm_expansion {
        return Err(conflict(
            "Reordering changes effective access; preview and confirm",
        ));
    }
    let rows = sqlx::query("SELECT user_id,value FROM agent_memberships WHERE agent_id=?")
        .bind(&id)
        .fetch_all(&mut *tx)
        .await
        .map_err(anyhow::Error::from)?;
    for row in rows {
        let mut membership = store.unseal_agent(&row.get::<Vec<u8>, _>("value"))?;
        let level = crate::capabilities::membership_level(
            Some(&membership),
            serde_json::from_value(membership["relationship"].clone())
                .map_err(anyhow::Error::from)?,
        )?;
        if body.ladder.levels.contains_key(&level) {
            continue;
        }
        let replacement = body
            .reassignments
            .get(&level)
            .filter(|r| r.as_str() != "operator" && body.ladder.levels.contains_key(*r))
            .ok_or_else(|| bad("Choose a replacement for every removed assigned level"))?;
        membership["capability_level_id"] = json!(replacement);
        if membership["relationship"] != "revoked" && membership["origin"] != "removed" {
            membership["relationship"] = json!(if replacement == "visitor" {
                "caller"
            } else {
                "member"
            });
        }
        membership["agent_administrator"] = json!(false);
        membership["revision"] = json!(membership["revision"]
            .as_u64()
            .unwrap_or(0)
            .checked_add(1)
            .ok_or_else(|| bad("Membership revision overflow"))?);
        sqlx::query("UPDATE agent_memberships SET value=? WHERE user_id=? AND agent_id=?")
            .bind(store.seal_agent(&membership)?)
            .bind(row.get::<String, _>("user_id"))
            .bind(&id)
            .execute(&mut *tx)
            .await
            .map_err(anyhow::Error::from)?;
    }
    body.ladder.close_new_levels(&before);
    body.ladder.revision = body
        .expected_revision
        .checked_add(1)
        .ok_or_else(|| bad("Ladder revision overflow"))?;
    metadata
        .as_object_mut()
        .ok_or_else(|| anyhow!("Invalid agent metadata"))?
        .remove("ability_permissions");
    metadata.as_object_mut().unwrap().remove("tool_permissions");
    metadata["capability_levels"] =
        serde_json::to_value(&body.ladder).map_err(anyhow::Error::from)?;
    sqlx::query("UPDATE agents SET metadata=?,revision=revision+1 WHERE id=?")
        .bind(store.seal_agent(&metadata)?)
        .bind(&id)
        .execute(&mut *tx)
        .await
        .map_err(anyhow::Error::from)?;
    sqlx::query("INSERT INTO docs(key,value) VALUES(?,?)")
        .bind(format!("agent:{id}:ladder_audit:{}", body.ladder.revision))
        .bind(store.seal_agent(
            &json!({"actor_id":actor,"revision":body.ladder.revision,"order":body.ladder.order}),
        )?)
        .execute(&mut *tx)
        .await
        .map_err(anyhow::Error::from)?;
    tx.commit().await.map_err(anyhow::Error::from)?;
    // Configuration applies at the next step: each tool call is re-decided against live
    // permissions, so a revoked tool is refused like a disabled one and running work is not
    // stopped; a waiting approval stays open and is checked against them when approved.
    Ok(Json(json!({"capability_levels":body.ladder})))
}
async fn summary(
    State(app): State<App>,
    Extension(identity): Extension<Value>,
    Path(id): Path<String>,
) -> Api {
    let user = identity["_user_id"].as_str().unwrap_or("");
    if !app
        .store
        .live_access(user, &id)
        .await
        .is_ok_and(|a| a.admitted())
    {
        return Err(ApiError(StatusCode::NOT_FOUND, "Agent unavailable".into()));
    }
    let store = app.store.for_agent(&id).await?;
    Ok(Json(
        json!({"conversation_privacy":store.access_repository().member_access(&id).await?.conversation_privacy}),
    ))
}
/// This agent's public sessions (active and archived) for the user `view` belongs to.
async fn agent_sessions(view: &Store, agent: &str) -> anyhow::Result<HashSet<String>> {
    let mut sessions = HashSet::new();
    for archived in [false, true] {
        for summary in view.ordered_sessions_status(archived).await? {
            if summary["agent_id"] == agent {
                if let Some(id) = summary["id"].as_str() {
                    sessions.insert(id.to_owned());
                }
            }
        }
    }
    Ok(sessions)
}

/// Messages in `sessions`.
async fn session_messages(view: &Store, sessions: &HashSet<String>) -> anyhow::Result<i64> {
    let counts: Vec<(String, i64)> =
        sqlx::query_as("SELECT session_id,COUNT(*) FROM chat GROUP BY session_id")
            .fetch_all(&view.pool)
            .await?;
    Ok(counts
        .into_iter()
        .filter(|(session, _)| sessions.contains(session))
        .map(|(_, count)| count)
        .sum())
}

/// This agent's public sessions and messages for one user, plus the account
/// profile (last login, display name, sign-up channel); other agents' activity
/// is excluded.
async fn activity(app: &App, user: &str, agent: &str) -> anyhow::Result<(usize, i64, Value)> {
    let view = app.store.for_user(user).await?;
    let sessions = agent_sessions(&view, agent).await?;
    let messages = session_messages(&view, &sessions).await?;
    let profile = app.store.user_profile(user).await?.unwrap_or(Value::Null);
    Ok((sessions.len(), messages, profile))
}

/// Whether `actor` may look up one more username now. Each answer tells whether a name has an
/// account, so an owner gets a small daily number; app administrators see every username on
/// the Users page and are not counted.
async fn lookup_allowed(app: &App, actor: &str, now: u64) -> Result<bool, ApiError> {
    use webagent_accounts_host::AccountsStore as _;
    let administrator = app
        .store
        .account_by_id(actor)
        .await?
        .is_some_and(|account| webagent_access::require_administrator(&account).is_ok());
    Ok(administrator
        || app
            .login_attempts
            .hit_shared(
                format!("member-lookup:{actor}"),
                MEMBER_LOOKUPS_PER_DAY,
                86_400,
                now,
            )
            .await)
}
/// Username lookups one owner may make in a day on the members page.
const MEMBER_LOOKUPS_PER_DAY: u32 = 20;

/// When `view`'s user last sent a message to `agent` (Unix seconds), from the newest turn
/// record of that agent; `None` when they never did.
async fn last_message_at(view: &Store, agent: &str) -> anyhow::Result<Option<i64>> {
    let newest: Option<String> =
        sqlx::query_scalar("SELECT key FROM docs WHERE key>=? AND key<? ORDER BY key DESC LIMIT 1")
            .bind(turn_prefix(agent))
            .bind(format!("turn:{agent};"))
            .fetch_optional(&view.pool)
            .await?;
    Ok(newest.and_then(|key| {
        key.strip_prefix(&turn_prefix(agent))?
            .get(..12)?
            .parse()
            .ok()
    }))
}

fn unix_now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |elapsed| {
            i64::try_from(elapsed.as_secs()).unwrap_or(i64::MAX)
        })
}

/// Each admitted user message is logged in the sender's own records, so limits
/// also count messages posted in other users' shared conversations.
fn turn_prefix(agent: &str) -> String {
    format!("turn:{agent}:")
}
async fn turns_since(view: &Store, agent: &str, since: i64) -> anyhow::Result<i64> {
    // `;` sorts right after `:`, closing this agent's key range.
    Ok(
        sqlx::query_scalar("SELECT COUNT(*) FROM docs WHERE key>=? AND key<?")
            .bind(format!("{}{since:012}", turn_prefix(agent)))
            .bind(format!("turn:{agent};"))
            .fetch_one(&view.pool)
            .await?,
    )
}
/// The turn record of `message_id` for `agent`, for a caller that writes it in its own
/// transaction on the sender's database.
pub(crate) fn turn_record(agent: &str, message_id: &str) -> (String, Value) {
    let now = unix_now();
    (
        format!("{}{now:012}:{message_id}", turn_prefix(agent)),
        json!(now),
    )
}
/// Records one admitted message for the acting user; a replayed message id (or one written
/// with its message) is recorded once, and entries older than the longest window are pruned.
pub(crate) async fn record_turn(app: &App, agent: &str, message_id: &str) -> anyhow::Result<()> {
    let view = app.store.for_user(crate::shared_chat::actor(app)).await?;
    let prefix = turn_prefix(agent);
    // Escape ids so `_` (as in `shared_default`) only matches itself.
    let literal = |text: &str| {
        text.replace('\\', "\\\\")
            .replace('%', "\\%")
            .replace('_', "\\_")
    };
    let seen: Option<i64> =
        sqlx::query_scalar("SELECT 1 FROM docs WHERE key LIKE ? ESCAPE '\\' LIMIT 1")
            .bind(format!("{}%:{}", literal(&prefix), literal(message_id)))
            .fetch_optional(&view.pool)
            .await?;
    if seen.is_none() {
        let (key, value) = turn_record(agent, message_id);
        view.put(&key, &value).await?;
    }
    sqlx::query("DELETE FROM docs WHERE key>=? AND key<?")
        .bind(&prefix)
        .bind(format!("{prefix}{:012}", unix_now() - 31 * 86_400))
        .execute(&view.pool)
        .await?;
    Ok(())
}
/// A level's 24-hour and 30-day message limits with one agent. The 24-hour one is capped by
/// the agent owner's plan (`ceilings`): its visitor ceiling for the Visitor level (widget
/// guests included), its member ceiling for every other level. Operators are never limited.
fn limit_windows(
    level: &crate::capabilities::CapabilityLevel,
    ceilings: &crate::access::OwnerLimits,
) -> [(Option<u32>, i64, &'static str); 2] {
    let ceiling = if level.id == "visitor" {
        ceilings.visitor_daily_turns
    } else {
        ceilings.member_daily_turns
    };
    [
        (
            webagent_access::run_limits::lower(level.daily_turns, ceiling),
            86_400,
            "24 hours",
        ),
        (level.monthly_turns, 30 * 86_400, "30 days"),
    ]
}

/// Refuses a new user message once the user's level cap for this agent (within the owner's
/// plan `ceilings`) is reached over the last 24 hours or 30 days, and alerts the agent's
/// `owner` (once a day, no names). Operators are never limited.
pub(crate) async fn enforce_turn_limits(
    app: &App,
    user: &str,
    agent: &str,
    owner: &str,
    level: &crate::capabilities::CapabilityLevel,
    ceilings: &crate::access::OwnerLimits,
) -> Result<(), ApiError> {
    let windows = limit_windows(level, ceilings);
    if level.id == "operator" || windows.iter().all(|(limit, _, _)| limit.is_none()) {
        return Ok(());
    }
    let view = app.store.for_user(user).await?;
    for (limit, span, label) in windows {
        let Some(limit) = limit else { continue };
        let used = turns_since(&view, agent, unix_now() - span).await?;
        if used >= i64::from(limit) {
            use webagent_engine::usage_ledger as ledger;
            if let Err(error) = ledger::raise_owner_alert(
                &app.store.app_pool,
                owner,
                &ledger::agent_alert(ledger::ALERT_LEVEL_LIMITS, agent),
                ledger::day(unix_now() as u64),
                100,
                0,
            )
            .await
            {
                tracing::warn!("Owner alert not raised: {error}");
            }
            return Err(ApiError(
                StatusCode::FORBIDDEN,
                format!(
                    "Message limit reached: {} allows {limit} message{} per {label} with this agent. Try again later.",
                    level.name,
                    if limit == 1 { "" } else { "s" }
                ),
            ));
        }
    }
    Ok(())
}

/// The caller's remaining messages under their level's limits for this agent.
async fn allowance(
    State(app): State<App>,
    Extension(identity): Extension<Value>,
    Path(id): Path<String>,
) -> Api {
    let user = identity["_user_id"].as_str().unwrap_or("");
    let access = app
        .store
        .live_access(user, &id)
        .await
        .ok()
        .filter(|access| access.admitted())
        .ok_or_else(|| ApiError(StatusCode::NOT_FOUND, "Agent unavailable".into()))?;
    let mut limits = Vec::new();
    if access.capability_level.id != "operator" {
        let view = app.store.for_user(user).await?;
        for (limit, span, label) in limit_windows(&access.capability_level, &access.owner_totals())
        {
            let Some(limit) = limit else { continue };
            let used = turns_since(&view, &id, unix_now() - span).await?;
            limits.push(json!({"limit":limit,"used":used,"window":label}));
        }
    }
    Ok(Json(json!({"limits":limits})))
}

/// One-time notice to a requester once an Operator decides their request.
async fn notify_access_decision(
    app: &App,
    agent: &str,
    user: &str,
    approved: bool,
) -> anyhow::Result<()> {
    app.store
        .for_user(user)
        .await?
        .put(
            &format!("access_notice:{agent}"),
            &json!({"agent_id":agent,"decision":if approved {"approved"} else {"declined"},"at":unix_now()}),
        )
        .await
}

/// Returns and clears the caller's pending access-decision notices.
async fn take_access_notices(State(app): State<App>, Extension(identity): Extension<Value>) -> Api {
    let user = identity["_user_id"]
        .as_str()
        .ok_or_else(|| bad("Sign in required"))?;
    let view = app.store.for_user(user).await?;
    let notices = view.list("access_notice:").await?;
    for notice in &notices {
        if let Some(agent) = notice["agent_id"].as_str() {
            view.delete(&format!("access_notice:{agent}")).await?;
        }
    }
    Ok(Json(json!({"notices":notices})))
}

/// Pending access requests (user id -> requested_at) live in the agent store,
/// so recording one never bumps the agent revision.
const ACCESS_REQUESTS_MAX: usize = 200;
fn requests_key(agent: &str) -> String {
    format!("agent:{agent}:access_requests")
}
async fn access_requests(store: &Store, agent: &str) -> anyhow::Result<Map<String, Value>> {
    Ok(store
        .get(&requests_key(agent))
        .await?
        .and_then(|value| value.as_object().cloned())
        .unwrap_or_default())
}
async fn drop_access_request(store: &Store, agent: &str, user: &str) -> anyhow::Result<bool> {
    let mut requests = access_requests(store, agent).await?;
    let existed = requests.remove(user).is_some();
    if existed {
        store
            .put(&requests_key(agent), &Value::Object(requests))
            .await?;
    }
    Ok(existed)
}

/// The caller's own request state for an agent they cannot use yet.
async fn access_request_status(
    State(app): State<App>,
    Extension(identity): Extension<Value>,
    Path(id): Path<String>,
) -> Api {
    let user = identity["_user_id"]
        .as_str()
        .ok_or_else(|| bad("Sign in required"))?;
    let store = app
        .store
        .for_agent(&id)
        .await
        .map_err(|_| ApiError(StatusCode::NOT_FOUND, "Agent unavailable".into()))?;
    let requested = access_requests(&store, &id).await?.contains_key(user);
    Ok(Json(json!({"requested":requested})))
}

/// A signed-in app account without any membership asks the agent's Operators
/// for access; guests, members and blocked users cannot request.
async fn request_access(
    State(app): State<App>,
    Extension(identity): Extension<Value>,
    Path(id): Path<String>,
) -> Api {
    let user = identity["_user_id"]
        .as_str()
        .ok_or_else(|| bad("Sign in required"))?;
    if !app
        .store
        .account_by_id(user)
        .await?
        .is_some_and(|account| account["role"] != "guest")
    {
        return Err(ApiError(
            StatusCode::FORBIDDEN,
            "Sign in with an app account to request access".into(),
        ));
    }
    let _guard = app.gate.lock().await;
    let store = app
        .store
        .for_agent(&id)
        .await
        .map_err(|_| ApiError(StatusCode::NOT_FOUND, "Agent unavailable".into()))?;
    if store
        .access_repository()
        .resolved_membership(user, &id)
        .await?
        .is_some()
    {
        return Err(conflict(
            "Your access to this agent is already set by its Operators",
        ));
    }
    let mut requests = access_requests(&store, &id).await?;
    if !requests.contains_key(user) {
        if requests.len() >= ACCESS_REQUESTS_MAX {
            return Err(conflict(
                "Too many pending access requests; try again later",
            ));
        }
        if let Some(wait) = crate::request_limits::access_request(&app, user).await {
            return Err(ApiError(
                StatusCode::TOO_MANY_REQUESTS,
                format!("Too many access requests. Try again in {wait} seconds."),
            ));
        }
        requests.insert(user.to_owned(), json!(unix_now()));
        store
            .put(&requests_key(&id), &Value::Object(requests))
            .await?;
    }
    Ok(Json(json!({"requested":true})))
}

/// Operator declines a pending request without changing any membership.
async fn dismiss_access_request(
    State(app): State<App>,
    Extension(identity): Extension<Value>,
    Path((id, user)): Path<(String, String)>,
) -> Api {
    let _guard = app.gate.lock().await;
    let store = operator(&app, &identity, &id).await?;
    if drop_access_request(&store, &id, &user).await? {
        notify_access_decision(&app, &id, &user, false).await?;
    }
    Ok(Json(json!({"requested":false})))
}

/// Every user's recorded actions on this agent, read-only, for its Agent Operators.
async fn actions(
    State(app): State<App>,
    Extension(identity): Extension<Value>,
    Path(id): Path<String>,
) -> Api {
    operator(&app, &identity, &id).await?;
    let actions = crate::actions::audit_list(&app.store, Some(&id)).await?;
    Ok(Json(json!({"actions": actions})))
}

pub fn router() -> Router<App> {
    Router::new()
        .route("/agents/{id}/actions", get(actions))
        .route("/agents/{id}/members", get(read).put(update))
        .route("/agents/{id}/capability-ladder", put(ladder))
        .route("/agents/{id}/access-summary", get(summary))
        .route(
            "/agents/{id}/access-request",
            get(access_request_status).post(request_access),
        )
        .route("/agents/{id}/allowance", get(allowance))
        .route("/access-notices", axum::routing::post(take_access_notices))
        .route(
            "/agents/{id}/access-requests/{user}",
            axum::routing::delete(dismiss_access_request),
        )
}

#[cfg(test)]
mod reassignment_tests {
    use super::*;
    #[tokio::test]
    async fn turn_limits_count_recent_user_turns_and_spare_operators() {
        let (_root, app) = crate::runtime_tests::fixture().await;
        let agent = "shared_default";
        let account = app
            .store
            .create_user_account("limited", "fixture-password-hash")
            .await
            .unwrap();
        let user = account["user_id"].as_str().unwrap().to_owned();
        let view = app.store.for_user(&user).await.unwrap();
        // Two recent turns, one outside both windows and one with another agent.
        for (index, (target, at)) in [
            (agent, unix_now()),
            (agent, unix_now()),
            (agent, 1),
            ("other", unix_now()),
        ]
        .into_iter()
        .enumerate()
        {
            view.put(&format!("turn:{target}:{at:012}:m{index}"), &json!(at))
                .await
                .unwrap();
        }
        let mut level = app.store.capability_levels(agent).await.unwrap().levels["member"].clone();
        let none = crate::access::OwnerLimits::default();
        // The owner's plan caps a level with no limit of its own, and a higher one.
        let plan = crate::access::OwnerLimits {
            member_daily_turns: Some(2),
            visitor_daily_turns: Some(100),
            ..Default::default()
        };
        let error = enforce_turn_limits(&app, &user, agent, "admin", &level, &plan)
            .await
            .unwrap_err();
        assert!(error.1.contains("2 messages per 24 hours"), "{}", error.1);
        level.daily_turns = Some(50);
        assert!(
            enforce_turn_limits(&app, &user, agent, "admin", &level, &plan)
                .await
                .is_err()
        );
        // The visitor ceiling does not apply to members.
        let visitors_only = crate::access::OwnerLimits {
            visitor_daily_turns: Some(1),
            ..Default::default()
        };
        level.daily_turns = None;
        assert!(
            enforce_turn_limits(&app, &user, agent, "admin", &level, &visitors_only)
                .await
                .is_ok()
        );
        level.monthly_turns = Some(3);
        assert!(
            enforce_turn_limits(&app, &user, agent, "admin", &level, &none)
                .await
                .is_ok()
        );
        level.daily_turns = Some(2);
        let error = enforce_turn_limits(&app, &user, agent, "admin", &level, &none)
            .await
            .unwrap_err();
        assert_eq!(error.0, StatusCode::FORBIDDEN);
        assert!(error.1.contains("2 messages per 24 hours"));
        level.daily_turns = Some(1);
        let error = enforce_turn_limits(&app, &user, agent, "admin", &level, &none)
            .await
            .unwrap_err();
        assert!(error.1.contains("allows 1 message per 24 hours"));
        level.id = "operator".into();
        assert!(
            enforce_turn_limits(&app, &user, agent, "admin", &level, &none)
                .await
                .is_ok()
        );
        // The refusals alerted the agent's owner once today (no names).
        let alerts = webagent_engine::usage_ledger::current_owner_alerts(
            &app.store.app_pool,
            "admin",
            webagent_engine::usage_ledger::day(unix_now() as u64),
        )
        .await
        .unwrap();
        assert_eq!(
            alerts,
            vec![(
                webagent_engine::usage_ledger::agent_alert(
                    webagent_engine::usage_ledger::ALERT_LEVEL_LIMITS,
                    agent
                ),
                100,
                0
            )]
        );
        // A replayed message id is logged once for the acting user.
        record_turn(&app, agent, "replayed").await.unwrap();
        record_turn(&app, agent, "replayed").await.unwrap();
        let admin = app.store.for_user("admin").await.unwrap();
        assert_eq!(turns_since(&admin, agent, 0).await.unwrap(), 1);
    }
    /// #644: a change for many accounts stops what they started before it, not what a still
    /// allowed account starts while the others' chats are being closed.
    #[tokio::test]
    async fn work_started_after_a_change_goes_on() {
        let (_root, app) = crate::runtime_tests::fixture().await;
        let mut runs = Vec::new();
        for age in [60, 0] {
            let sid = crate::runtime_tests::conversation(&app).await;
            let id = crate::runtime_tests::queued(&app, &sid).await;
            let mut run = app.run(&id).await.unwrap();
            run["created_at"] = json!(crate::now() - age);
            app.save(&mut run).await.unwrap();
            runs.push(id);
        }
        let never = || std::future::ready(false);
        let changed_at = crate::now() - 30;
        crate::phase3_api::stop_runs_now(&app, "admin", None, "test", true, changed_at, never)
            .await
            .unwrap();
        assert_eq!(app.run(&runs[0]).await.unwrap()["status"], "stopped");
        assert_eq!(app.run(&runs[1]).await.unwrap()["status"], "queued");
    }
    /// #644: a message sent right after rights were withdrawn does not keep the chat's older
    /// browser sign-in, host job or terminals open.
    #[tokio::test]
    async fn newer_work_does_not_keep_old_chat_resources_open() {
        let (_root, app) = crate::runtime_tests::fixture().await;
        let sid = crate::runtime_tests::conversation(&app).await;
        let run = crate::runtime_tests::queued(&app, &sid).await;
        let browser = format!("administrator_browser:{sid}");
        app.store.put(&browser, &json!({})).await.unwrap();
        let worker = tokio::net::UnixListener::bind(&app.tool_socket).unwrap();
        // The change is older than the chat's only run.
        let changed_at = crate::now() - 30;
        let stopping = tokio::spawn({
            let app = app.clone();
            async move {
                let never = || std::future::ready(false);
                crate::phase3_api::stop_runs_now(
                    &app, "admin", None, "test", false, changed_at, never,
                )
                .await
            }
        });
        let asked = tokio::time::timeout(std::time::Duration::from_secs(30), worker.accept())
            .await
            .expect("the tool worker is asked to close the chat's terminals")
            .unwrap();
        assert!(app.store.get(&browser).await.unwrap().is_none());
        drop((asked, worker));
        // Nobody confirmed the shutdown, and that is reported.
        assert!(stopping.await.unwrap().is_err());
        assert_eq!(app.run(&run).await.unwrap()["status"], "queued");
    }
    /// #644: access is withdrawn first and the app-wide gate is free while a stuck tool worker
    /// keeps a chat of the member from closing: other writes go on, and nothing of the member
    /// starts again in that gap.
    #[tokio::test]
    async fn blocking_a_member_withdraws_access_first_and_frees_the_gate() {
        let wait = std::time::Duration::from_secs;
        let (_root, app) = crate::runtime_tests::fixture().await;
        let agent = "shared_default";
        let account = app
            .store
            .create_user_account("blocked-member", "fixture-password-hash")
            .await
            .unwrap();
        let user = account["user_id"].as_str().unwrap().to_owned();
        app.store
            .update_account_access(
                &user,
                1,
                crate::access::AccountStatus::Active,
                app.store.full_user_tier().await,
            )
            .await
            .unwrap();
        let member = app
            .store
            .assign_agent_membership(
                "admin",
                &user,
                agent,
                crate::access::Relationship::Member,
                false,
                0,
            )
            .await
            .unwrap();
        let mut caller = app.clone();
        caller.store = app.store.for_user(&user).await.unwrap();
        let sid = crate::runtime_tests::conversation(&caller).await;
        let run = crate::runtime_tests::queued(&caller, &sid).await;
        // Takes the call and never answers it.
        let worker = tokio::net::UnixListener::bind(&app.tool_socket).unwrap();
        let blocking = tokio::spawn(update(
            State(app.clone()),
            Extension(json!({"_user_id":"admin"})),
            Path(agent.into()),
            Json(MemberUpdate {
                user_id: user.clone(),
                level_id: None,
                blocked: true,
                expected_revision: member["revision"].as_u64().unwrap(),
            }),
        ));
        let _held = tokio::time::timeout(wait(30), worker.accept())
            .await
            .expect("the member's chat is being closed")
            .unwrap();
        drop(
            tokio::time::timeout(wait(3), app.gate.lock())
                .await
                .expect("other writes go on"),
        );
        assert_eq!(caller.run(&run).await.unwrap()["status"], "stopped");
        let refused = tokio::time::timeout(
            wait(5),
            crate::api::message_admission::send(
                State(caller.clone()),
                Path(sid.clone()),
                Json(json!({"client_message_id":crate::uuid(),"text":"again"})),
            ),
        )
        .await
        .expect("the refusal does not wait for the stuck worker");
        assert!(refused.is_err(), "the blocked member starts nothing new");
        assert!(caller
            .store
            .runs_with_status(&["queued", "running"])
            .await
            .unwrap()
            .is_empty());
        let _ = tokio::time::timeout(wait(60), blocking)
            .await
            .expect("blocking ends")
            .unwrap();
    }
    #[tokio::test]
    async fn access_requests_are_recorded_listed_and_resolved_by_an_operator_decision() {
        let (_root, app) = crate::runtime_tests::fixture().await;
        let agent = "shared_default";
        let store = app.store.for_agent(agent).await.unwrap();
        let raw: Vec<u8> = sqlx::query_scalar("SELECT metadata FROM agents WHERE id=?")
            .bind(agent)
            .fetch_one(&store.agent_pool)
            .await
            .unwrap();
        let mut metadata = store.unseal_agent(&raw).unwrap();
        metadata["member_access"] = json!({"visitor_access":false,"app_login_members":false,"conversation_privacy":"private"});
        sqlx::query("UPDATE agents SET metadata=? WHERE id=?")
            .bind(store.seal_agent(&metadata).unwrap())
            .bind(agent)
            .execute(&store.agent_pool)
            .await
            .unwrap();
        let account = app
            .store
            .create_user_account("asker", "fixture-password-hash")
            .await
            .unwrap();
        let user = account["user_id"].as_str().unwrap().to_owned();
        let asker = json!({"_user_id":user});
        let _ = request_access(
            State(app.clone()),
            Extension(asker.clone()),
            Path(agent.into()),
        )
        .await
        .unwrap();
        let Json(status) = access_request_status(
            State(app.clone()),
            Extension(asker.clone()),
            Path(agent.into()),
        )
        .await
        .unwrap();
        assert_eq!(status["requested"], true);
        let admin = json!({"_user_id":"admin"});
        let Json(listing) = read(
            State(app.clone()),
            Extension(admin.clone()),
            Path(agent.into()),
            Query(HashMap::new()),
        )
        .await
        .unwrap();
        assert_eq!(listing["access_requests"][0]["user_id"], user.as_str());
        let _ = update(
            State(app.clone()),
            Extension(admin),
            Path(agent.into()),
            Json(MemberUpdate {
                user_id: user.clone(),
                level_id: Some("member".into()),
                blocked: false,
                expected_revision: listing["access_requests"][0]["revision"].as_u64().unwrap(),
            }),
        )
        .await
        .unwrap();
        let Json(status) = access_request_status(
            State(app.clone()),
            Extension(asker.clone()),
            Path(agent.into()),
        )
        .await
        .unwrap();
        assert_eq!(status["requested"], false);
        // Now a member: asking again is refused rather than re-queued.
        assert!(
            request_access(State(app), Extension(asker), Path(agent.into()))
                .await
                .is_err()
        );
    }
    #[tokio::test]
    async fn activity_counts_only_this_agents_sessions_and_messages() {
        let (_root, app) = crate::runtime_tests::fixture().await;
        let user = app.store.for_user("admin").await.unwrap();
        for (sid, agent, messages) in [
            ("mine", "shared_default", 2),
            ("elsewhere", "other-agent", 1),
        ] {
            user.put(
                &format!("session:{sid}"),
                &json!({"id":sid,"title":sid,"agent_id":agent}),
            )
            .await
            .unwrap();
            for index in 0..messages {
                sqlx::query("INSERT INTO chat(id,session_id,run_id,role,content,created_at) VALUES(?,?,?,?,?,?)")
                    .bind(format!("{sid}-{index}")).bind(sid).bind("run-test").bind("user")
                    .bind(user.seal(&json!("hi")).unwrap()).bind(1_i64).execute(&user.pool).await.unwrap();
            }
        }
        let (sessions, messages, _) = activity(&app, "admin", "shared_default").await.unwrap();
        assert_eq!((sessions, messages), (1, 2));
    }
    #[tokio::test]
    async fn owners_get_twenty_username_lookups_a_day_and_administrators_are_not_counted() {
        let (_root, app) = crate::runtime_tests::fixture().await;
        let owner = app
            .store
            .create_user_account("lookup-owner", "fixture-password-hash")
            .await
            .unwrap();
        let owner = owner["user_id"].as_str().unwrap().to_owned();
        for _ in 0..MEMBER_LOOKUPS_PER_DAY {
            assert!(lookup_allowed(&app, &owner, 1_000).await.unwrap());
        }
        assert!(!lookup_allowed(&app, &owner, 1_001).await.unwrap());
        assert!(lookup_allowed(&app, &owner, 1_000 + 86_400).await.unwrap());
        for _ in 0..=MEMBER_LOOKUPS_PER_DAY {
            assert!(lookup_allowed(&app, "admin", 1_000).await.unwrap());
        }
    }
    #[tokio::test]
    async fn last_message_reads_only_turns_with_this_agent() {
        let (_root, app) = crate::runtime_tests::fixture().await;
        let user = app.store.for_user("admin").await.unwrap();
        // Active only with another agent: nothing shows for this one.
        user.put("turn:other-agent:000000001000:m1", &json!(1000))
            .await
            .unwrap();
        assert_eq!(
            last_message_at(&user, "shared_default").await.unwrap(),
            None
        );
        user.put("turn:shared_default:000000000500:m2", &json!(500))
            .await
            .unwrap();
        user.put("turn:shared_default:000000000700:m3", &json!(700))
            .await
            .unwrap();
        assert_eq!(
            last_message_at(&user, "shared_default").await.unwrap(),
            Some(700)
        );
    }
    #[tokio::test]
    async fn deleting_a_level_reassigns_visitor_relationship_without_unblocking_or_restoring_removed_users(
    ) {
        let (_root, app) = crate::runtime_tests::fixture().await;
        let identity = json!({"_user_id":"admin"});
        let agent = "shared_default";
        let mut levels = app.store.capability_levels(agent).await.unwrap();
        let mut custom = levels.levels["member"].clone();
        custom.id = "custom".into();
        custom.name = "Custom".into();
        custom.outside_access.a2a = true;
        levels.levels.insert("custom".into(), custom);
        levels.order.insert(1, "custom".into());
        let Json(saved) = ladder(
            State(app.clone()),
            Extension(identity.clone()),
            Path(agent.into()),
            Json(LadderUpdate {
                expected_revision: levels.revision,
                ladder: levels,
                confirm_expansion: true,
                reassignments: BTreeMap::new(),
            }),
        )
        .await
        .unwrap();
        // A new level never starts open to outside agents.
        assert!(saved["capability_levels"]["levels"]["custom"]["outside_access"].is_null());
        let mut users = Vec::new();
        for name in ["explicit", "blocked", "removed"] {
            let account = app
                .store
                .create_user_account(name, "fixture-password-hash")
                .await
                .unwrap();
            let user = account["user_id"].as_str().unwrap().to_owned();
            app.store
                .access_repository()
                .manage_agent_member("admin", &user, agent, Some("custom"), false, 0)
                .await
                .unwrap();
            if name != "explicit" {
                app.store
                    .access_repository()
                    .manage_agent_member("admin", &user, agent, None, name == "blocked", 1)
                    .await
                    .unwrap();
            }
            users.push(user);
        }
        let mut levels: crate::capabilities::CapabilityLevels =
            serde_json::from_value(saved["capability_levels"].clone()).unwrap();
        levels.levels.remove("custom");
        levels.order.retain(|id| id != "custom");
        let _ = ladder(
            State(app.clone()),
            Extension(identity),
            Path(agent.into()),
            Json(LadderUpdate {
                expected_revision: levels.revision,
                ladder: levels,
                confirm_expansion: true,
                reassignments: BTreeMap::from([("custom".into(), "visitor".into())]),
            }),
        )
        .await
        .unwrap();
        for (index, user) in users.iter().enumerate() {
            let member = app
                .store
                .agent_membership(user, agent)
                .await
                .unwrap()
                .unwrap();
            assert_eq!(member["capability_level_id"], "visitor");
            assert_eq!(
                member["relationship"],
                if index == 1 { "revoked" } else { "caller" }
            );
            assert_eq!(member["agent_administrator"], false);
            assert_eq!(member["origin"], ["explicit", "blocked", "removed"][index]);
        }
    }
}
