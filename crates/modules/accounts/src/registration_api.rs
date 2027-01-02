//! Registration and persistent guest sign-in use the existing shared policy document.
use super::{
    authentication_api::{login_admitted, origin},
    self_service::required,
};
use crate::{
    api::{Api, Error, Host},
    LoginAttempts, RecordCodec, RegistrationMode, Repository,
};
use axum::{
    http::{HeaderMap, HeaderValue, StatusCode},
    response::{IntoResponse, Response},
    Json,
};
use serde_json::{json, Value};
fn bad(message: &str) -> Error {
    Error::Public(StatusCode::BAD_REQUEST, message.into())
}
fn conflict(message: &str) -> Error {
    Error::Public(StatusCode::CONFLICT, message.into())
}
/// Refuses an account in a group its agent left while the request was under way. Needs the gate.
async fn still_used<C: RecordCodec, H: Host>(
    repo: &Repository<'_, C>,
    host: &H,
    agent: Option<&str>,
) -> Result<(), Error> {
    if host.agent_uses(agent, &repo.group).await? {
        return Ok(());
    }
    Err(conflict(
        "This agent changed its accounts; reload and try again",
    ))
}
fn policy_mode<H: Host>(host: &H) -> Result<RegistrationMode, Error> {
    Ok(RegistrationMode::from_policy(&host.registration_policy()?)?)
}
pub async fn access_mode<H: Host>(host: &H) -> Api {
    let policy = host.registration_policy()?;
    let open = RegistrationMode::from_policy(&policy)? == RegistrationMode::Open;
    Ok(Json(
        json!({"access_mode":if open{"public_registered"}else{"admin_approval"},"guest_access":open,"onboarding_agent":if open{json!("shared_default")}else{Value::Null},"revision":policy["revision"].as_u64().unwrap_or(0)}),
    ))
}
pub async fn set_mode<H: Host>(host: &H, identity: &Value, body: &Value) -> Api {
    host.administrator(identity).await?;
    let mode = required(body, "access_mode", 32)?;
    if !matches!(mode, "admin_approval" | "public_registered") {
        return Err(bad("Invalid access mode"));
    }
    let _guard = host.gate().lock().await;
    let expected = body["expected_revision"]
        .as_u64()
        .ok_or_else(|| bad("Expected policy revision required"))?;
    host.set_registration_policy(
        if mode == "public_registered" {
            "open"
        } else {
            "restricted"
        },
        Some(expected),
    )
    .map_err(|_| conflict("Policy save rejected; reload the current policy"))?;
    Ok(Json(
        json!({"access_mode":mode,"guest_access":mode=="public_registered"}),
    ))
}
/// The guest a sign-up upgrades: the one the request's own cookie names, when it is still an active,
/// approved, non-test guest at the generation the cookie carries.
async fn guest_for_upgrade<C: RecordCodec>(
    repo: &Repository<'_, C>,
    headers: &HeaderMap,
    now: u64,
) -> Result<Option<Value>, Error> {
    let token = crate::session_token(headers);
    let Some(doc) = repo.auth_document(token).await? else {
        return Ok(None);
    };
    if doc["expires"].as_u64().unwrap_or(0) <= now {
        return Ok(None);
    }
    let Some(id) = doc["user_id"].as_str() else {
        return Ok(None);
    };
    let Some(account) = repo.account_by_id(id).await? else {
        return Ok(None);
    };
    let upgradable = account["role"] == "guest"
        && !crate::is_test_account(&account)
        && account["status"] == "active"
        && account["is_approved"] == true
        && account["generation"] == doc["generation"];
    Ok(upgradable.then_some(account))
}

pub async fn register<C: RecordCodec, H: Host>(
    repo: &Repository<'_, C>,
    host: &H,
    attempts: &LoginAttempts,
    headers: &HeaderMap,
    body: &Value,
    secure: bool,
    request: crate::AdmissionContext,
) -> Result<Response, Error> {
    let crate::AdmissionContext { now, client } = request;
    origin(headers, secure)?;
    // A client's group exists only in an app that is set up.
    if repo.is_app() && !repo.has_admin_account().await? {
        return Err(conflict("Complete administrator setup first"));
    }
    let username = required(body, "username", 128)?.to_owned();
    let password = required(body, "password", 1024)?.to_owned();
    let display = body["display_name"]
        .as_str()
        .unwrap_or(&username)
        .to_owned();
    if !crate::password_length_ok(&password)
        || username.trim() != username
        || username.chars().any(char::is_control)
        || display.trim() != display
        || display.is_empty()
        || display.len() > 128
        || display.chars().any(char::is_control)
    {
        return Err(bad(
            "Invalid registration input; password must be at least 8 characters",
        ));
    }
    let limits = crate::RequestLimits::from_policy(&host.registration_policy()?)?;
    if !attempts
        .admit_with(&limits, crate::Admission::Registration, client, "", now)
        .await
    {
        return Err(Error::Public(
            StatusCode::TOO_MANY_REQUESTS,
            "Try again in one minute".into(),
        ));
    }
    let upgrading = if policy_mode(host)? == RegistrationMode::Open {
        guest_for_upgrade(repo, headers, now).await?
    } else {
        None
    };
    // One client's busy day never pauses sign-up at the app or at another client.
    let (counted, most) = if repo.is_app() {
        ("new_accounts".to_owned(), limits.new_accounts_per_day)
    } else {
        let clients = crate::groups::ClientAccounts::from_policy(&host.registration_policy()?)?;
        (
            format!("new_accounts:{}", repo.group.as_str()),
            clients.new_accounts_per_group_per_day,
        )
    };
    if upgrading.is_none() && !attempts.hit_shared(counted, most, 86_400, now).await {
        return Err(Error::Public(
            StatusCode::TOO_MANY_REQUESTS,
            "New accounts are paused for today; try again tomorrow".into(),
        ));
    }
    let hash = crate::hash_password(password.clone())
        .await
        .map_err(|error| {
            if error.is::<tokio::sync::TryAcquireError>() {
                Error::Public(
                    StatusCode::SERVICE_UNAVAILABLE,
                    "Password service busy; try again shortly".into(),
                )
            } else if error.is::<tokio::task::JoinError>() {
                bad("Registration unavailable")
            } else {
                bad("Password hashing failed")
            }
        })?;
    let guard = host.gate().lock().await;
    still_used(repo, host, body["agent"].as_str()).await?;
    let public = policy_mode(host)? == RegistrationMode::Open;
    if let (true, Some(guest)) = (public, upgrading) {
        let guest_id = guest["user_id"]
            .as_str()
            .ok_or_else(|| bad("Account unavailable"))?;
        let generation = guest["generation"]
            .as_str()
            .ok_or_else(|| bad("Account unavailable"))?;
        let taken = || conflict("Account creation rejected; username may already be registered");
        if repo.account_by_username(&username).await?.is_some() {
            return Err(taken());
        }
        if let Err(error) = repo
            .upgrade_guest(
                guest_id,
                generation,
                &username,
                &hash,
                &display,
                host.initial_user_access(),
            )
            .await
        {
            if repo.account_by_username(&username).await?.is_some() {
                return Err(taken());
            }
            return Err(if error.to_string() == crate::repository::GUEST_CHANGED {
                conflict("Guest session changed; sign in again")
            } else {
                Error::Storage(error)
            });
        }
        drop(guard);
        repo.logout(crate::session_token(headers)).await?;
        let mut response = login_admitted(
            repo,
            host,
            attempts,
            headers,
            &json!({"username":username,"password":password,"agent":body["agent"]}),
            secure,
            request,
        )
        .await?;
        response
            .headers_mut()
            .insert("cache-control", HeaderValue::from_static("no-store"));
        return Ok(response);
    }
    let created = repo
        .create_user_account(&username, &hash, host.initial_user_access())
        .await
        .map_err(|_| conflict("Account creation rejected; username may already be registered"))?;
    let id = created["user_id"]
        .as_str()
        .ok_or_else(|| bad("Account unavailable"))?;
    repo.update_user_profile(id, &username, &display).await?;
    if !public {
        return Ok(Json(json!({"user_id":id,"username":username,"display_name":display,"pending_approval":true})).into_response());
    }
    if repo.is_app() {
        host.activate_registered_user(id).await?;
    } else {
        repo.activate_person(id, host.initial_user_access()).await?;
    }
    drop(guard);
    let mut response = login_admitted(
        repo,
        host,
        attempts,
        headers,
        &json!({"username":username,"password":password,"agent":body["agent"]}),
        secure,
        request,
    )
    .await?;
    response
        .headers_mut()
        .insert("cache-control", HeaderValue::from_static("no-store"));
    Ok(response)
}
/// Longest name a guest can type, in characters.
const GUEST_NAME_MAX: usize = 40;

/// The name a guest typed, trimmed; `None` when it cannot be shown to others. Characters that
/// turn the writing direction are refused, since they could move the guest mark behind it.
pub fn guest_name(typed: &str) -> Option<&str> {
    let name = typed.trim();
    let unfit = |c: char| {
        c.is_control() || matches!(c as u32, 0x2028..=0x202e | 0x2066..=0x2069 | 0x200e | 0x200f)
    };
    let fits = !name.is_empty() && name.len() <= 128 && name.chars().count() <= GUEST_NAME_MAX;
    (fits && !name.chars().any(unfit)).then_some(name)
}

/// Signs the browser in as a guest: the guest its cookie still names, or a new one for
/// `target`, the agent the visitor is about to chat with (`None`: that agent takes no new
/// guests). A new guest is admitted before anything is created, so a refused visitor gets no
/// account; it spends none of the daily sign-up cap (`new_accounts_per_day`). Each new-guest
/// attempt past the per-minute limit is recorded in the guest creation log (`crate::guest_log`),
/// with location headers only when `via_edge` (the edge proved the client address). `name` is what
/// they typed ([`guest_name`]): a returning guest who has a name already keeps it. `home` is the
/// agent a client's guest arrives at.
#[allow(clippy::too_many_arguments)]
pub async fn guest_login<C: RecordCodec, H: Host>(
    repo: &Repository<'_, C>,
    host: &H,
    attempts: &LoginAttempts,
    headers: &HeaderMap,
    secure: bool,
    request: crate::AdmissionContext,
    via_edge: bool,
    target: Option<crate::GuestTarget>,
    name: Option<&str>,
    home: Option<&str>,
) -> Result<Response, Error> {
    let crate::AdmissionContext { now, client } = request;
    origin(headers, secure)?;
    let _guard = host.gate().lock().await;
    still_used(repo, host, home).await?;
    if policy_mode(host)? != RegistrationMode::Open {
        return Err(Error::Public(
            StatusCode::FORBIDDEN,
            "Guest access is not enabled".into(),
        ));
    }
    // A client's group exists only in an app that is set up.
    if repo.is_app() && !repo.has_admin_account().await? {
        return Err(conflict("Complete administrator setup first"));
    }
    let old_token = crate::session_token(headers);
    let limits = crate::RequestLimits::from_policy(&host.registration_policy()?)?;
    // The guest stays signed in as long as its chats with this agent are kept, renewed with use.
    let duration = u64::from(
        target
            .as_ref()
            .map_or(limits.default_guest_retention_days, |target| {
                target.retention_days
            }),
    ) * 86_400;
    let mut recovered = None;
    // A browser's first guest gets a random browser id, counted against the per-browser cap.
    let mut new_browser = None;
    if let Some(doc) = repo.auth_document(old_token).await? {
        if doc["expires"].as_u64().unwrap_or(0) > now {
            if let Some(id) = doc["user_id"].as_str() {
                if let Some(account) = repo.account_by_id(id).await? {
                    // A test visitor is reached only through its test sign-in.
                    if account["role"] != "guest" || crate::is_test_account(&account) {
                        return Err(conflict("Sign out before using guest access"));
                    }
                    if account["user_id"] == id
                        && account["generation"] == doc["generation"]
                        && account["status"] == "active"
                        && account["is_approved"] == true
                    {
                        recovered = Some(account);
                    }
                }
            }
        }
    }
    let account = if let Some(account) = recovered {
        if let (Some(name), Some(id)) = (name, account["user_id"].as_str()) {
            let profile = repo.user_profile(id).await?.unwrap_or_default();
            if profile["display_name"] == crate::repository::GUEST_NAME {
                let username = account["username"].as_str().unwrap_or(id);
                repo.update_user_profile(id, username, name).await?;
            }
        }
        account
    } else {
        if !attempts
            .admit_with(&limits, crate::Admission::Guest, client, "", now)
            .await
        {
            return Err(Error::Public(
                StatusCode::TOO_MANY_REQUESTS,
                "Try again in one minute".into(),
            ));
        }
        let target = target.ok_or_else(|| {
            Error::Public(
                StatusCode::FORBIDDEN,
                "This agent does not take guests; sign in to chat".into(),
            )
        })?;
        let browser = crate::browser_id(headers)
            .map_or_else(|| uuid::Uuid::new_v4().to_string(), str::to_owned);
        let attempt = crate::guest_log::GuestAttempt {
            client,
            via_edge,
            browser: Some(&browser),
            via: "app",
            site: None,
            headers,
        };
        let entry = repo
            .admit_guest(&limits, &target, &attempt, now)
            .await?
            .map_err(|refusal| {
                let (status, message) = refusal.answer();
                Error::Public(status, message.into())
            })?;
        new_browser = Some(browser);
        let account = repo
            .create_named_guest_account(host.initial_guest_access(), name)
            .await?;
        if let Some(id) = account["user_id"].as_str() {
            repo.guest_entry_created(entry, id).await?;
            host.guest_created(id, now).await?;
        }
        account
    };
    let identity = crate::identity(&account)?;
    let generation = account["generation"]
        .as_str()
        .ok_or_else(|| bad("Account unavailable"))?;
    let mut extra = repo.home(home);
    extra["rolling"] = json!(duration);
    let session = repo
        .issue_record(&identity, generation, now, "Guest browser", duration, extra)
        .await?;
    repo.logout(old_token).await?;
    let mut response =
        Json(json!({"csrf_token":session.csrf,"user_id":identity.user_id,"is_guest":true}))
            .into_response();
    response.headers_mut().insert(
        "set-cookie",
        HeaderValue::from_str(&crate::session_cookie(&session.token, duration, secure))
            .map_err(|_| bad("Guest session unavailable"))?,
    );
    if let Some(browser) = new_browser {
        response.headers_mut().append(
            "set-cookie",
            HeaderValue::from_str(&crate::browser_cookie(&browser, secure))
                .map_err(|_| bad("Guest session unavailable"))?,
        );
    }
    Ok(response)
}
