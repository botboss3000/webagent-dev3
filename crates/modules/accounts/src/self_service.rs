//! Current-account operations; caller supplies the authenticated identity and shared gate.
use crate::api::{Api, Error, Host};
use crate::sign_in_changes::{announce, Change};
use crate::{RecordCodec, Repository};
use axum::{http::StatusCode, Json};
use serde_json::{json, Value};
fn bad(message: &str) -> Error {
    Error::Public(StatusCode::BAD_REQUEST, message.into())
}
fn sign_in() -> Error {
    Error::Public(StatusCode::UNAUTHORIZED, "Sign in required".into())
}
pub(crate) fn required<'a>(body: &'a Value, name: &str, max: usize) -> Result<&'a str, Error> {
    let value = body[name]
        .as_str()
        .ok_or_else(|| bad(&format!("{name} is required")))?;
    if value.is_empty() || value.len() > max {
        return Err(bad(&format!("{name} has invalid length")));
    }
    Ok(value)
}
/// "Name taken" answers one account may get in a day; past it every username change waits
/// until the day ends, so names cannot be tested one after another.
pub(crate) const NAME_TAKEN_TRIES: u32 = 5;
/// The answer to a username another account holds.
pub const NAME_TAKEN: &str = "This username is not available";

/// `PUT /auth/profile` `{"display_name", "username", "current_password"?}`. A new username
/// needs the current password or a fresh proof of this sign-in (`email::confirmed`); a
/// display-name change needs neither.
pub async fn update_profile<C: RecordCodec, H: Host>(
    repo: &Repository<'_, C>,
    host: &H,
    attempts: &crate::LoginAttempts,
    doc: &Value,
    body: &Value,
    now: u64,
) -> Api {
    if doc["_role"] == "guest" {
        return Err(Error::Public(
            StatusCode::FORBIDDEN,
            "Register an account to edit a profile".into(),
        ));
    }
    let display = required(body, "display_name", 128)?.trim();
    let username = required(body, "username", 128)?.trim();
    if display.is_empty() || display.chars().any(char::is_control) {
        return Err(bad("Invalid display name"));
    }
    if username.is_empty() || username.chars().any(char::is_control) {
        return Err(bad("Invalid username"));
    }
    let id = doc["_user_id"]
        .as_str()
        .ok_or_else(|| bad("Account unavailable"))?;
    let account = repo.account_by_id(id).await?.ok_or_else(sign_in)?;
    let renamed = account["username"].as_str() != Some(username);
    if !renamed {
        return Ok(Json(repo.update_user_profile(id, username, display).await?));
    }
    crate::email::confirmed(repo, host, attempts, doc, &account, body, id, now).await?;
    // Held from the count to the write, so renames sent together cannot all read the count
    // before the first one raises it.
    let _guard = host.gate().lock().await;
    let key = format!("name-taken:{id}");
    if attempts.retry_after(&key, NAME_TAKEN_TRIES, now).await > 0 {
        return Err(Error::Public(
            StatusCode::TOO_MANY_REQUESTS,
            "Too many usernames tried today. Try again tomorrow.".into(),
        ));
    }
    if repo
        .account_by_username(username)
        .await?
        .is_some_and(|other| other["user_id"].as_str() != Some(id))
    {
        attempts
            .hit_shared(key, NAME_TAKEN_TRIES, 86_400, now)
            .await;
        return Err(Error::Public(StatusCode::CONFLICT, NAME_TAKEN.into()));
    }
    let profile = repo.update_user_profile(id, username, display).await?;
    drop(_guard);
    announce(host, id, Change::UsernameChanged).await;
    Ok(Json(profile))
}
/// `PUT /auth/time-zone {time_zone, source}`: the account's IANA time zone. `source` is
/// `manual` (chosen on the account page; always written) or `browser` (filled in by the app;
/// written only while the person has not chosen one by hand). Guests are refused: a guest's
/// zone travels with each message and is never stored on an account.
pub async fn update_time_zone<C: RecordCodec>(
    repo: &Repository<'_, C>,
    doc: &Value,
    body: &Value,
) -> Api {
    if doc["_role"] == "guest" {
        return Err(Error::Public(
            StatusCode::FORBIDDEN,
            "A guest's time zone is not stored".into(),
        ));
    }
    let zone = body["time_zone"].as_str().unwrap_or("");
    if !crate::valid_time_zone(zone) {
        return Err(bad(
            "Unknown time zone; use an IANA name such as Europe/Berlin",
        ));
    }
    let manual = match body["source"].as_str() {
        Some("manual") => true,
        Some("browser") => false,
        _ => return Err(bad("source must be manual or browser")),
    };
    let id = doc["_user_id"]
        .as_str()
        .ok_or_else(|| bad("Account unavailable"))?;
    Ok(Json(repo.set_time_zone(id, zone, manual).await?))
}
pub async fn session_policy<C: RecordCodec>(repo: &Repository<'_, C>, doc: &Value) -> Api {
    Ok(Json(
        json!({"days":repo.session_days(doc["_user_id"].as_str().unwrap_or("admin")).await?}),
    ))
}
pub async fn update_session_policy<C: RecordCodec>(
    repo: &Repository<'_, C>,
    doc: &Value,
    body: &Value,
) -> Api {
    if doc["_role"] == "guest" {
        return Err(Error::Public(
            StatusCode::FORBIDDEN,
            "Guest sign-in duration is fixed".into(),
        ));
    }
    let days = body["days"]
        .as_u64()
        .filter(|days| [1, 7, 30, 90].contains(days))
        .ok_or_else(|| bad("Invalid sign-in duration"))?;
    repo.set_session_days(doc["_user_id"].as_str().unwrap_or("admin"), days)
        .await?;
    Ok(Json(json!({"days":days})))
}
pub async fn list_auth_sessions<C: RecordCodec>(
    repo: &Repository<'_, C>,
    doc: &Value,
    now: u64,
) -> Api {
    let id = doc["_user_id"].as_str().unwrap_or("admin");
    let account = repo.account_state(id).await?.ok_or_else(sign_in)?;
    let key = doc["_auth_key"].as_str().unwrap_or("");
    let sessions=repo.auth_sessions(id,account["generation"].as_str().unwrap_or(""),now).await?.into_iter().map(|s|json!({"id":s["id"],"user_agent":s["user_agent"],"created_at":s["created_at"],"expires_at":s["expires_at"],"current":s["key"]==key})).collect::<Vec<_>>();
    Ok(Json(json!({"sessions":sessions})))
}
pub async fn revoke_auth_session<C: RecordCodec>(
    repo: &Repository<'_, C>,
    doc: &Value,
    id: &str,
    now: u64,
) -> Api {
    let user = doc["_user_id"].as_str().unwrap_or("admin");
    let account = repo.account_state(user).await?.ok_or_else(sign_in)?;
    let session = repo
        .auth_sessions(user, account["generation"].as_str().unwrap_or(""), now)
        .await?
        .into_iter()
        .find(|s| s["id"] == id)
        .ok_or_else(|| Error::Public(StatusCode::NOT_FOUND, "Sign-in session not found".into()))?;
    let current = session["key"] == doc["_auth_key"];
    repo.delete_auth_key(session["key"].as_str().unwrap_or(""))
        .await?;
    Ok(Json(json!({"ok":true,"current":current})))
}
pub async fn change_password<C: RecordCodec, H: Host>(
    repo: &Repository<'_, C>,
    host: &H,
    doc: &Value,
    body: &Value,
    attempts: &crate::LoginAttempts,
    now: u64,
) -> Api {
    let current = required(body, "current_password", 1024)?.to_owned();
    let next = required(body, "new_password", 1024)?;
    if !crate::password_length_ok(next) {
        return Err(bad("New password must be at least 8 characters"));
    }
    let id = doc["_user_id"].as_str().unwrap_or("admin");
    // A paused sign-in is refused before it uses the allowance all the account's sign-ins share.
    crate::second_factor::recheck_open(repo, doc, id, now).await?;
    let limits = crate::RequestLimits::from_policy(&host.registration_policy()?)?;
    if !attempts
        .admit_with(
            &limits,
            crate::Admission::PasswordChange,
            std::net::Ipv4Addr::UNSPECIFIED.into(),
            id,
            now,
        )
        .await
    {
        return Err(Error::Public(
            StatusCode::TOO_MANY_REQUESTS,
            "Try again in one minute".into(),
        ));
    }
    let account = repo.account_by_id(id).await?.ok_or_else(sign_in)?;
    crate::second_factor::recheck_password(
        repo,
        host,
        attempts,
        doc,
        &account,
        &current,
        "Current password is incorrect",
        now,
    )
    .await?;
    let generation = account["generation"]
        .as_str()
        .ok_or_else(|| bad("Account unavailable"))?;
    let next_hash = crate::hash_password(next.into())
        .await
        .map_err(|error| crate::api::password_error(error, "Password hashing failed"))?;
    let _guard = host.gate().lock().await;
    repo.replace_user_password(
        id,
        generation,
        &next_hash,
        &uuid::Uuid::new_v4().to_string(),
    )
    .await
    .map_err(|_| {
        Error::Public(
            StatusCode::CONFLICT,
            "Account changed; sign in again".into(),
        )
    })?;
    Ok(Json(json!({"ok":true,"sign_in_required":true})))
}
