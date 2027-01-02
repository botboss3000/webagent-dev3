//! Accounts endpoints use borrowed records and explicit host authorization/storage adapters.
use crate::{RecordCodec, Repository};
use axum::{http::StatusCode, Json};
use serde::Deserialize;
use serde_json::{json, Value};
use std::future::Future;
#[derive(Debug)]
pub enum Error {
    Public(StatusCode, String),
    Storage(anyhow::Error),
}
impl From<anyhow::Error> for Error {
    fn from(error: anyhow::Error) -> Self {
        Self::Storage(error)
    }
}
pub type Result<T> = std::result::Result<T, Error>;
pub type Api = Result<Json<Value>>;
fn invalid(message: &str) -> Error {
    Error::Public(StatusCode::BAD_REQUEST, message.into())
}
fn stale(message: &str) -> Error {
    Error::Public(StatusCode::CONFLICT, message.into())
}
/// Access authorizes; Storage supplies already scoped tenant counts. No Accounts SQL is delegated.
pub trait Host: Sync {
    fn initial_user_access(&self) -> crate::InitialAccess<'_>;
    fn administrator<'a>(
        &'a self,
        identity: &'a Value,
    ) -> impl Future<Output = Result<()>> + Send + 'a;
    fn account_view(&self, record: &Value) -> Result<Value>;
    /// The person's sessions and messages; `None` when their own database cannot be read, which
    /// must not take the list from everybody else (#999).
    fn user_counts<'a>(
        &'a self,
        user: &'a str,
    ) -> impl Future<Output = Result<Option<(i64, i64)>>> + Send + 'a;

    fn initial_guest_access(&self) -> crate::InitialAccess<'_>;
    fn administrator_account(&self, record: &Value) -> Result<bool>;
    fn registration_policy(&self) -> Result<Value>;
    fn set_registration_policy(&self, registration: &str, expected: Option<u64>) -> Result<()>;
    fn create_administrator<'a>(
        &'a self,
        username: &'a str,
        hash: &'a str,
        generation: &'a str,
    ) -> impl Future<Output = Result<()>> + Send + 'a;
    fn activate_registered_user<'a>(
        &'a self,
        id: &'a str,
    ) -> impl Future<Output = Result<()>> + Send + 'a;
    fn gate(&self) -> &webagent_gate::Gate;
    /// Whether the agent a page named (`None`: none) uses the accounts of `group` now. Asked with
    /// the gate held before an account is made: the group was chosen before waiting for it. A host
    /// with one group of accounts has nothing to compare.
    fn agent_uses<'a>(
        &'a self,
        agent: Option<&'a str>,
        group: &'a crate::groups::AccountsId,
    ) -> impl Future<Output = Result<bool>> + Send + 'a {
        let _ = (agent, group);
        async { Ok(true) }
    }
    /// Put a short security `message` on the account's Notifications page (a passkey was
    /// added or removed). A host without that page does nothing.
    fn account_notice<'a>(
        &'a self,
        user: &'a str,
        message: &'a str,
    ) -> impl Future<Output = Result<()>> + Send + 'a {
        let _ = (user, message);
        async { Ok(()) }
    }
    /// A new guest `id` was created at `now`: the host schedules its retention visit.
    fn guest_created<'a>(
        &'a self,
        id: &'a str,
        now: u64,
    ) -> impl Future<Output = Result<()>> + Send + 'a {
        let _ = (id, now);
        async { Ok(()) }
    }
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NewAccount {
    pub username: String,
    pub password: String,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProfileChange {
    pub username: String,
    pub display_name: String,
}
pub async fn accounts<C: RecordCodec, H: Host>(
    repo: &Repository<'_, C>,
    host: &H,
    identity: &Value,
) -> Api {
    host.administrator(identity).await?;
    let mut accounts = Vec::new();
    let (records, unreadable) = repo.list_account_records().await?;
    for raw in records {
        let record = crate::access_records::state(&raw);
        let mut account = host.account_view(&record)?;
        account["email"] = crate::email::admin_summary(&raw);
        let id = record["user_id"]
            .as_str()
            .ok_or_else(|| anyhow::anyhow!("Account has no stable identity"))?;
        account["profile"] = repo.listed_profile(id).await?.unwrap_or_else(|| json!({}));
        let counts = host.user_counts(id).await?;
        account["session_count"] = json!(counts.map(|(sessions, _)| sessions));
        account["message_count"] = json!(counts.map(|(_, messages)| messages));
        accounts.push(account);
    }
    Ok(Json(json!({"accounts":accounts,"unreadable":unreadable})))
}
pub async fn create_account<C: RecordCodec, H: Host>(
    repo: &Repository<'_, C>,
    host: &H,
    identity: &Value,
    body: NewAccount,
) -> Api {
    host.administrator(identity).await?;
    if !crate::password_length_ok(&body.password) {
        return Err(invalid("Password must be 8-1024 characters"));
    }
    let hash = crate::hash_password(body.password).await.map_err(|error| {
        if error.is::<tokio::sync::TryAcquireError>() {
            Error::Public(
                StatusCode::SERVICE_UNAVAILABLE,
                "Password service busy; try again shortly".into(),
            )
        } else if error.is::<tokio::task::JoinError>() {
            invalid("Password hashing unavailable")
        } else {
            invalid("Password hashing failed")
        }
    })?;
    let account = repo
        .create_user_account(&body.username, &hash, host.initial_user_access())
        .await
        .map_err(|_| stale("Account creation rejected; check username and existing accounts"))?;
    Ok(Json(json!({"account":account})))
}
/// The refusal of a change to one's own username on the Users page.
pub const OWN_USERNAME_ON_ACCOUNT_PAGE: &str =
    "Change your own username under Manage account, which asks for your password or a passkey";
pub async fn change_profile<C: RecordCodec, H: Host>(
    repo: &Repository<'_, C>,
    host: &H,
    identity: &Value,
    id: &str,
    body: ProfileChange,
) -> Api {
    host.administrator(identity).await?;
    let before = repo.account_by_id(id).await?;
    let renamed = before
        .as_ref()
        .is_some_and(|account| account["username"] != body.username.as_str());
    // One's own username needs the password or a passkey, which only Manage account asks for.
    if renamed && identity["_user_id"].as_str() == Some(id) {
        return Err(Error::Public(
            StatusCode::FORBIDDEN,
            OWN_USERNAME_ON_ACCOUNT_PAGE.into(),
        ));
    }
    let _guard = host.gate().lock().await;
    let profile = repo
        .update_user_profile(id, &body.username, &body.display_name)
        .await
        .map_err(|_| invalid("Profile update rejected"))?;
    drop(_guard);
    if renamed {
        crate::sign_in_changes::announce(host, id, crate::sign_in_changes::Change::UsernameChanged)
            .await;
    }
    Ok(Json(profile))
}
pub async fn account_sessions<C: RecordCodec, H: Host>(
    repo: &Repository<'_, C>,
    host: &H,
    identity: &Value,
    id: &str,
    now: u64,
) -> Api {
    host.administrator(identity).await?;
    let account = repo
        .account_state(id)
        .await?
        .ok_or_else(|| invalid("Account not found"))?;
    let sessions = repo
        .auth_sessions(id, account["generation"].as_str().unwrap_or(""), now)
        .await?;
    let public:Vec<Value>=sessions.into_iter().map(|s|json!({"id":s["id"],"user_agent":s["user_agent"],"created_at":s["created_at"],"expires_at":s["expires_at"]})).collect();
    Ok(Json(json!({"sessions":public})))
}
pub async fn revoke_account_session<C: RecordCodec, H: Host>(
    repo: &Repository<'_, C>,
    host: &H,
    identity: &Value,
    id: &str,
    session_id: &str,
    now: u64,
) -> Api {
    host.administrator(identity).await?;
    let _guard = host.gate().lock().await;
    let account = repo
        .account_state(id)
        .await?
        .ok_or_else(|| invalid("Account not found"))?;
    let sessions = repo
        .auth_sessions(id, account["generation"].as_str().unwrap_or(""), now)
        .await?;
    let session = sessions
        .iter()
        .find(|s| s["id"] == session_id)
        .ok_or_else(|| invalid("Sign-in session not found"))?;
    repo.delete_auth_key(
        session["key"]
            .as_str()
            .ok_or_else(|| anyhow::anyhow!("Invalid session key"))?,
    )
    .await?;
    Ok(Json(json!({"revoked":true})))
}

pub(crate) fn password_error(error: anyhow::Error, message: &str) -> Error {
    if error.is::<tokio::sync::TryAcquireError>() {
        Error::Public(
            StatusCode::SERVICE_UNAVAILABLE,
            "Password service busy; try again shortly".into(),
        )
    } else {
        Error::Public(StatusCode::BAD_REQUEST, message.into())
    }
}

/// `GET /admin/access/guest-creations` query: the window in days (default 7), entries listed
/// (default 50, at most 200) and refusals only.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GuestCreationsQuery {
    pub days: Option<u32>,
    pub limit: Option<u32>,
    pub refused: Option<bool>,
}
/// `GET /admin/access/guest-creations`: the guest creation log for an administrator
/// (`crate::guest_log`), with the detail and count retention it is kept under.
pub async fn guest_creations<C: RecordCodec, H: Host>(
    repo: &Repository<'_, C>,
    host: &H,
    identity: &Value,
    query: GuestCreationsQuery,
    now: u64,
) -> Api {
    host.administrator(identity).await?;
    let days = query.days.unwrap_or(7);
    if !(1..=3650).contains(&days) {
        return Err(invalid("days must be 1..=3650"));
    }
    let limits = crate::RequestLimits::from_policy(&host.registration_policy()?)?;
    let mut view = repo
        .guest_creations(
            days,
            query.limit.unwrap_or(50),
            query.refused.unwrap_or(false),
            now,
        )
        .await?;
    view["detail_days"] = json!(limits.guest_log_days);
    view["count_days"] = json!(limits.guest_log_count_days);
    Ok(Json(view))
}
