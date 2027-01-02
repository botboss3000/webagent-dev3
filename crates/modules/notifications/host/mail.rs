//! Account mail in the API process: the one sender task, and the administrator's Mail section
//! (settings view, content-free counts and the test mail). Rules, the outbox and the SMTP
//! client live in `webagent_notifications::mail`; this adapter binds them to the app's
//! application pool and codec. Only the API process runs the sender, so only its container
//! needs the password file.
use axum::{Extension, Json};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::path::Path;
use std::time::Duration;
#[cfg(test)]
use webagent_access_host_storage::AccessRepositoryStore;
use webagent_accounts::groups::{self, Due};
use webagent_accounts_host::group_accounts::GroupAccounts;
use webagent_accounts_host::AccountsStore;
use webagent_notifications::mail::outbox::{self, Outcome, Queued};
use webagent_notifications::mail::{self, smtp, Message, Settings};

#[cfg(test)]
use crate::store::StoreRootExt;
use crate::{bad, conflict, now, Api, App, State};

/// Longest the sender waits without a hint; it then reads the settings and password file again.
const IDLE: Duration = Duration::from_secs(300);
/// Longest wait after something failed.
const RETRY: Duration = Duration::from_secs(60);
/// Most mails one pass sends before it looks at the outbox again.
const BATCH: usize = 20;

fn now_seconds() -> i64 {
    i64::try_from(now()).unwrap_or(i64::MAX)
}

/// The sender: woken by a queue hint, by the next retry time, or every [`IDLE`].
pub(crate) async fn service(app: App) {
    if outbox::recover(&app.store.app_pool).await.is_err() {
        tracing::error!("Mail outbox unavailable");
    }
    loop {
        let wait = pass(&app).await.unwrap_or_else(|_| {
            tracing::warn!("Mail pass deferred");
            RETRY
        });
        tokio::select! {
            () = app.stop.cancelled() => return,
            () = mail::wait(wait) => {}
        }
    }
}

/// Turn waiting password reset requests into reset mails, then take over the mail account
/// changes left for the outbox (also while mail is not set up). A reset request only queues an
/// entry, so its answer never waits on the account lookup (`webagent_accounts::password_reset`).
/// A failure is logged and the pass goes on; requests dropped at a full queue are logged as an
/// error, so a flood files a detected issue instead of passing silently.
///
/// The app's own accounts come first, then the client groups something happened in.
///
/// Returns how long the sender may wait at most: less when mail was left behind.
async fn account_mail(app: &App, settings: Option<&Settings>) -> Duration {
    let mut wait = mail_of(app, &GroupAccounts::App(&app.store), settings).await;
    let pool = &app.store.app_pool;
    let due = groups::take_due(pool, Due::Mail, now_seconds()).await;
    for due in due.unwrap_or_else(|error| {
        tracing::warn!(%error, "Client accounts with waiting mail could not be listed");
        wait = RETRY;
        Vec::new()
    }) {
        let visited = async {
            let accounts = GroupAccounts::open(&app.store, due.group.clone()).await?;
            // Left behind: the group stays due in a few minutes, as `take_due` put it down.
            if mail_of(app, &accounts, settings).await == RETRY {
                return Ok(());
            }
            match accounts.repository().next_mail_visit(now_seconds()).await? {
                Some(at) => due.again(pool, at).await,
                None => due.done(pool).await,
            }
        };
        let visited: anyhow::Result<()> = visited.await;
        if let Err(error) = visited {
            tracing::warn!(%error, group = due.group.as_str(), "Mail of a client's accounts not taken over; tried again");
        }
    }
    let dropped = webagent_accounts::password_reset::take_dropped_requests();
    if dropped > 0 {
        tracing::error!(
            dropped,
            "Password reset requests dropped: the request queue was full"
        );
    }
    wait
}

/// [`account_mail`] for one group of accounts.
async fn mail_of(app: &App, accounts: &GroupAccounts<'_>, settings: Option<&Settings>) -> Duration {
    let accounts = accounts.repository();
    let resets = async {
        let mut names = HashMap::new();
        for agent in accounts.reset_agents().await? {
            if let Some(name) = webagent_app_access::phase3_api::agent_name(app, &agent).await {
                names.insert(agent, name);
            }
        }
        accounts
            .send_requested_resets(settings, &names, now_seconds())
            .await
    };
    if let Err(error) = resets.await {
        tracing::warn!(%error, "Password reset request pass failed");
    }
    if let Err(error) = accounts.hand_over_mail(now_seconds()).await {
        tracing::warn!(%error, "Mail of account changes not taken over; tried again");
        return RETRY;
    }
    IDLE
}

/// One pass: retention, waiting password reset requests and mail of account changes, then up to
/// [`BATCH`] due mails, with what came in during each send taken over after it; returns how long
/// to wait.
async fn pass(app: &App) -> anyhow::Result<Duration> {
    let pool = &app.store.app_pool;
    outbox::prune(&mut *pool.acquire().await?, now_seconds()).await?;
    let settings = Settings::live().ok().filter(Settings::configured);
    let mut longest = account_mail(app, settings.as_ref()).await;
    let Some(settings) = settings else {
        return Ok(longest);
    };
    // No usable password file: mail stays queued (retention drops what expires meanwhile).
    let Ok(password) = smtp::read_password(Path::new(mail::PASSWORD_FILE)) else {
        return Ok(longest);
    };
    for _ in 0..BATCH {
        let started = now_seconds();
        let Some(claimed) = outbox::claim(pool, started).await? else {
            break;
        };
        let message = app
            .store
            .unseal(&claimed.content)
            .ok()
            .as_ref()
            .and_then(Message::from_value);
        let outcome = match message {
            _ if claimed.expires_at <= started => Outcome::Dropped,
            Some(message) => smtp::send(&settings, &password, &message, started).await,
            None => Outcome::Permanent("message".into()),
        };
        outbox::finish(
            pool,
            &claimed,
            &outcome,
            &settings.retry_minutes,
            now_seconds(),
        )
        .await?;
        // A slow send must not hold other mail back for a whole batch.
        longest = account_mail(app, Some(&settings)).await;
    }
    Ok(match outbox::next_due(pool).await? {
        Some(at) => Duration::from_secs(
            u64::try_from(at - now_seconds())
                .unwrap_or(0)
                .clamp(1, longest.as_secs()),
        ),
        None => longest,
    })
}

/// Whether the password file is usable, without showing anything from it.
fn password_state() -> &'static str {
    let path = Path::new(mail::PASSWORD_FILE);
    if smtp::read_password(path).is_ok() {
        "ready"
    } else if std::fs::symlink_metadata(path).is_err() {
        "missing"
    } else {
        "refused"
    }
}

/// The administrator's Mail section: settings (no secret), password file state, counts.
pub(crate) async fn status(State(app): State<App>) -> Api {
    let settings = Settings::live().ok();
    let counts = outbox::counts(&app.store.app_pool, now_seconds()).await?;
    Ok(Json(json!({
        "settings": settings.map_or_else(|| json!({"configured": false}), |s| s.view()),
        "password_file": password_state(),
        "counts": counts,
    })))
}

/// Queue the administrator's test mail to `to` and wake the sender, which hands it over.
async fn queue_test(
    app: &App,
    settings: &Settings,
    user_id: &str,
    to: &str,
    now: i64,
) -> anyhow::Result<Queued> {
    let queued = app
        .store
        .accounts_repository()
        .queue_test_mail(&settings.limits, user_id, to, now)
        .await?;
    mail::wake();
    Ok(queued)
}

/// `POST /admin/mail/test` `{"to": address}`: a fixed-text test mail (administrators only,
/// through the admin layer). Refused with [`mail::NOT_SET_UP`] on a server without settings.
pub(crate) async fn send_test(
    State(app): State<App>,
    Extension(doc): Extension<Value>,
    Json(body): Json<Value>,
) -> Api {
    let settings = Settings::live()
        .ok()
        .filter(Settings::configured)
        .ok_or_else(|| conflict(mail::NOT_SET_UP))?;
    let to = body
        .as_object()
        .filter(|object| object.keys().all(|key| key == "to"))
        .and_then(|object| object.get("to"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|to| mail::valid_address(to))
        .ok_or_else(|| bad("Enter one email address"))?;
    let user_id = doc["_user_id"]
        .as_str()
        .ok_or_else(|| bad("Account unavailable"))?;
    let queued = queue_test(&app, &settings, user_id, to, now_seconds()).await?;
    Ok(Json(json!({"queued": queued == Queued::Queued})))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runtime_tests::fixture;
    use axum::body::Body;
    use tower::ServiceExt;

    fn configured() -> Settings {
        let mut value: Value =
            serde_json::from_slice(include_bytes!("../../../../config/notifications/mail.json"))
                .unwrap();
        value["smtp"]["host"] = "smtp.example.com".into();
        value["smtp"]["username"] = "sender".into();
        value["smtp"]["from_address"] = "noreply@example.com".into();
        value["app_url"] = "https://app.example.com".into();
        // The live file's limits may be changed on the server; tests use fixed ones.
        value["limits"] = serde_json::json!({"per_minute": 30, "per_day": 500, "per_address_per_hour": 3,
            "per_address_per_day": 6, "verification_per_account_per_hour": 3,
            "verification_per_account_per_day": 10});
        Settings::parse(&serde_json::to_vec(&value).unwrap()).unwrap()
    }

    async fn member(app: &App) -> String {
        let account = app
            .store
            .create_user_account("mail-member", "fixture-long-password-hash")
            .await
            .unwrap();
        let id = account["user_id"].as_str().unwrap().to_owned();
        app.store
            .update_account_access(&id, 1, crate::access::AccountStatus::Active, "free")
            .await
            .unwrap();
        let account = app.store.account_by_id(&id).await.unwrap().unwrap();
        let token = crate::runtime_tests::new_cookie();
        app.store
            .put_account_doc(
                &format!("auth:{}", crate::digest(&json!(token))),
                &json!({"user_id":id,"csrf":"fixture","expires":now()+3600,
                    "generation":account["generation"]}),
            )
            .await
            .unwrap();
        format!("v3_session={token}")
    }

    async fn call(app: &App, method: &str, auth: (&str, &str), body: Value) -> (u16, Value) {
        let (cookie, csrf) = auth;
        let uri = if method == "GET" {
            "/api/v3/admin/mail"
        } else {
            "/api/v3/admin/mail/test"
        };
        let response = crate::router(app.clone())
            .oneshot(
                axum::http::Request::builder()
                    .method(method)
                    .uri(uri)
                    .header("cookie", cookie)
                    .header("content-type", "application/json")
                    .header("x-csrf-token", csrf)
                    .body(Body::from(body.to_string()))
                    .unwrap(),
            )
            .await
            .unwrap();
        let status = response.status().as_u16();
        let bytes = axum::body::to_bytes(response.into_body(), 65_536)
            .await
            .unwrap();
        (
            status,
            serde_json::from_slice(&bytes).unwrap_or(Value::Null),
        )
    }

    #[tokio::test]
    async fn mail_routes_refuse_members_and_answer_not_set_up_without_settings() {
        let (_root, app) = fixture().await;
        let user = member(&app).await;
        for method in ["GET", "POST"] {
            let (status, _) = call(
                &app,
                method,
                (&user, "fixture"),
                json!({"to":"a@example.com"}),
            )
            .await;
            assert!(matches!(status, 403 | 404), "{method}: {status}");
        }
        let cookie = crate::runtime_tests::ability_auth(&app).await;
        let admin = (cookie.as_str(), "ability-fixture");
        // The section reports what the live settings say (the file may be filled in on the
        // server); without a server the test mail refuses.
        let set_up = Settings::live().ok().is_some_and(|s| s.configured());
        let (status, view) = call(&app, "GET", admin, Value::Null).await;
        assert_eq!(status, 200);
        assert_eq!(view["settings"]["configured"], set_up);
        assert_eq!(view["counts"]["waiting"], 0);
        if !set_up {
            let (status, answer) = call(&app, "POST", admin, json!({"to":"a@example.com"})).await;
            assert_eq!(status, 409);
            assert_eq!(answer["error"], mail::NOT_SET_UP);
        }
    }

    #[tokio::test]
    async fn administrator_test_mail_is_queued_sealed_and_capped() {
        let (_root, app) = fixture().await;
        let settings = configured();
        let now = now_seconds();
        let to = "owner@example.com";
        assert_eq!(
            queue_test(&app, &settings, "admin", to, now).await.unwrap(),
            Queued::Queued
        );
        app.store
            .accounts_repository()
            .hand_over_mail(now)
            .await
            .unwrap();
        let (lookup, content): (Vec<u8>, Vec<u8>) =
            sqlx::query_as("SELECT to_lookup,content FROM mail_outbox WHERE status='queued'")
                .fetch_one(&app.store.app_pool)
                .await
                .unwrap();
        assert_eq!(
            lookup,
            app.store
                .accounts_repository()
                .address_lookup(to)
                .await
                .unwrap()
        );
        // The address is only inside the sealed content.
        assert!(!content
            .windows(to.len())
            .any(|window| window == to.as_bytes()));
        assert_eq!(
            Message::from_value(&app.store.unseal(&content).unwrap()).unwrap(),
            mail::test_message(to)
        );
        // Three to one address in an hour; the fourth is held back.
        for _ in 0..2 {
            queue_test(&app, &settings, "admin", to, now).await.unwrap();
        }
        assert_eq!(
            queue_test(&app, &settings, "admin", to, now).await.unwrap(),
            Queued::Held
        );
    }

    #[tokio::test]
    async fn mail_left_behind_is_tried_again_soon_and_its_request_is_no_error() {
        let (_root, app) = fixture().await;
        let pool = &app.store.app_pool;
        sqlx::query(
            "CREATE TRIGGER stop BEFORE INSERT ON mail_outbox
            BEGIN SELECT RAISE(ABORT,'stopped'); END",
        )
        .execute(pool)
        .await
        .unwrap();
        let settings = configured();
        let queued = queue_test(&app, &settings, "admin", "a@example.com", now_seconds());
        assert_eq!(queued.await.unwrap(), Queued::Queued);
        assert_eq!(account_mail(&app, None).await, RETRY);
        sqlx::query("DROP TRIGGER stop")
            .execute(pool)
            .await
            .unwrap();
        assert_eq!(account_mail(&app, None).await, IDLE);
        let waiting: i64 =
            sqlx::query_scalar("SELECT COUNT(*) FROM mail_outbox WHERE status='queued'")
                .fetch_one(pool)
                .await
                .unwrap();
        assert_eq!(waiting, 1);
    }
}
