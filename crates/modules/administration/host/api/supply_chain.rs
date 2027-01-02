//! The dependency (supply-chain) scan for administrators: the Dashboard card's route and the
//! scan watch that raises administrator alerts. Report-only: nothing here updates anything.
//!
//! The build broker reads the host scanner's summary file with its own guards
//! (`v3_supply_chain`); the app container gains no new mount or file access. The projection is
//! parsed again strictly by `webagent_administration::supply_chain`. The route answers 404 to
//! any caller who is not a signed-in administrator, so its existence is not disclosed.
//!
//! The nightly opt-in test run (`v3_opt_in_tests`, parsed by
//! `webagent_administration::opt_in_tests`) shares the route layer and the watch: it is the
//! other report-only host check the Dashboard shows and alerts on. The watch also reads the
//! build queue hold from the dashboard feed (`webagent_administration::queue_hold`) and raises
//! `broker_queue_held` once per uncertain release that holds the queue.
//!
//! The same watch reads the status of the host's protected copy of account events
//! (`webagent_administration::audit_copy`) from the runtime folder, without the broker.
use axum::extract::Request;
use axum::http::StatusCode;
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use serde_json::Value;

use axum::Router;

use crate::{Api, ApiError, App, State};

/// `/admin/supply-chain` behind the 404-on-refusal administrator check; the caller adds the
/// sign-in layer outside it (an unauthenticated caller gets the usual sign-in refusal).
pub(crate) fn router(app: &App) -> Router<App> {
    Router::new()
        .route("/admin/supply-chain", get(read))
        .route("/admin/opt-in-tests", get(read_opt_in))
        .route_layer(middleware::from_fn_with_state(app.clone(), hidden))
}

/// The administrator check of `admin_auth`, with every refusal reported as not found.
async fn hidden(State(app): State<App>, request: Request, next: Next) -> Response {
    let allowed = match request.extensions().get::<Value>() {
        Some(identity) => crate::phase3_api::administrator(&app, identity)
            .await
            .is_ok(),
        None => false,
    };
    if !allowed {
        return ApiError(StatusCode::NOT_FOUND, "Not found".into()).into_response();
    }
    next.run(request).await
}

#[cfg(feature = "administrator")]
fn limits() -> (webagent_administration::supply_chain::Thresholds, u64) {
    let scan = webagent_notifications::alerts::Config::live().supply_chain;
    (
        webagent_administration::supply_chain::Thresholds {
            stale_days: scan.stale_days,
            missed_check_hours: scan.missed_check_hours,
        },
        scan.check_seconds,
    )
}

#[cfg(feature = "administrator")]
#[allow(clippy::cast_precision_loss)]
fn now() -> f64 {
    crate::now() as f64
}

/// The Dashboard card: the newest scan's view, or `unavailable` when the broker cannot be
/// reached and `failed` when its report is refused.
#[cfg(feature = "administrator")]
async fn read(State(app): State<App>) -> Api {
    use webagent_administration::supply_chain;
    let (thresholds, _) = limits();
    let output = webagent_administration_host::dashboard::supply_chain(
        &crate::tools::administrator::Host(&app),
    )
    .await;
    let view = match output {
        Ok(output) => match supply_chain::parse(&output) {
            Ok(report) => supply_chain::view(&report, thresholds, now()),
            Err(_) => serde_json::json!({"schema_version":1,"state":"failed","available":false,
                "reason":"malformed","stale_days":thresholds.stale_days,"targets":[]}),
        },
        Err(_) => serde_json::json!({"schema_version":1,"state":"unavailable","available":false,
            "reason":"broker_unavailable","stale_days":thresholds.stale_days,"targets":[]}),
    };
    Ok(axum::Json(view))
}

#[cfg(not(feature = "administrator"))]
async fn read() -> Api {
    Err(ApiError(StatusCode::NOT_FOUND, "Not found".into()))
}

/// The opt-in tests card: the newest nightly run's view, or `unavailable` when the broker
/// cannot be reached and `unreadable` when its report is refused.
#[cfg(feature = "administrator")]
async fn read_opt_in(State(app): State<App>) -> Api {
    use webagent_administration::opt_in_tests;
    let output = webagent_administration_host::dashboard::opt_in_tests(
        &crate::tools::administrator::Host(&app),
    )
    .await;
    let view = match output {
        Ok(output) => match opt_in_tests::parse(&output) {
            Ok(report) => opt_in_tests::view(&report, now()),
            Err(_) => serde_json::json!({"schema_version":1,"state":"unreadable","groups":[]}),
        },
        Err(_) => serde_json::json!({"schema_version":1,"state":"unavailable","groups":[]}),
    };
    Ok(axum::Json(view))
}

#[cfg(not(feature = "administrator"))]
async fn read_opt_in() -> Api {
    Err(ApiError(StatusCode::NOT_FOUND, "Not found".into()))
}

/// Read the scan summary every `check_seconds` (one broker read; no per-account work) and
/// raise an administrator alert for new fixable high/critical findings, a failed or
/// unreadable scan, or a stale scan. What was alerted is kept in one memory row, so a restart
/// or the same finding in a later scan does not alert again.
// The administrator account it reads as comes from the Unix-only Host Admin adapter.
#[cfg(all(feature = "administrator", unix))]
pub(crate) async fn watch(app: App) {
    // Let start-up finish before the first broker read. The held build queue is read every
    // QUEUE_HOLD_SECONDS; the scan and opt-in checks keep their own check_seconds cadence.
    let mut wait = std::time::Duration::from_secs(60);
    let mut scan_due = tokio::time::Instant::now();
    let mut failures_due = tokio::time::Instant::now();
    let mut audit_copy_due = tokio::time::Instant::now();
    loop {
        tokio::select! {
            () = app.stop.cancelled() => break,
            () = tokio::time::sleep(wait) => {}
        }
        wait = std::time::Duration::from_secs(QUEUE_HOLD_SECONDS);
        if tokio::time::Instant::now() >= audit_copy_due {
            audit_copy_due =
                tokio::time::Instant::now() + std::time::Duration::from_secs(AUDIT_COPY_SECONDS);
            let status = webagent_configuration::paths::runtime()
                .join(webagent_administration::audit_copy::STATUS);
            if let Err(error) = check_audit_copy(&app.store.app_pool, &status, crate::now()).await {
                tracing::warn!("The check of the protected copy of account events failed: {error}");
            }
        }
        if webagent_administration::broker_sleep::asleep(&app.build_socket) {
            continue; // these reads would wake it; each stays due until it is awake
        }
        if tokio::time::Instant::now() >= scan_due {
            let (thresholds, every) = limits();
            scan_due = tokio::time::Instant::now() + std::time::Duration::from_secs(every);
            if let Err(error) = check(&app, thresholds).await {
                tracing::debug!("Dependency scan check deferred: {error}");
            }
            if let Err(error) = check_opt_in(&app).await {
                tracing::debug!("Opt-in test check deferred: {error}");
            }
        }
        if let Err(error) = check_queue_hold(&app).await {
            tracing::debug!("Build queue hold check deferred: {error}");
        }
        if tokio::time::Instant::now() >= failures_due {
            failures_due = tokio::time::Instant::now()
                + std::time::Duration::from_secs(
                    webagent_administration::broker_failures::CHECK_SECONDS,
                );
            if let Err(error) = check_broker_failures(&app).await {
                tracing::debug!("Broker failures check deferred: {error}");
            }
        }
    }
}

/// One read of the broker's own failures (brief 11): file each new start-failure run and broker-side release
/// failure once; three reads in a row that get no answer are one high entry. What was filed is kept in one memory
/// row, so a restart does not file it again.
#[cfg(all(feature = "administrator", unix))]
async fn check_broker_failures(app: &App) -> anyhow::Result<()> {
    use webagent_administration::broker_failures::{self, Item, Memory, MEMORY_KEY};
    use webagent_notifications::alerts;
    if !webagent_administration::tools::installed() {
        return Ok(());
    }
    let mut caller = app.clone();
    caller.store = app
        .store
        .for_user(&super::host_admin::watch_administrator(app).await?)
        .await?;
    let pool = &app.store.app_pool;
    let memory = Memory::from_value(alerts::memory(pool, MEMORY_KEY).await?.as_ref());
    let output = webagent_administration_host::dashboard::broker_failures(
        &crate::tools::administrator::Host(&caller),
    )
    .await;
    let (items, next) = match output {
        Ok(value) => broker_failures::decide(&broker_failures::parse(&value), &memory),
        Err(error) => {
            tracing::debug!("Broker failures read got no answer: {}", error.1);
            let (item, next) = broker_failures::unanswered(&memory);
            (item.into_iter().collect(), next)
        }
    };
    for Item {
        place,
        cause,
        high,
        meta,
    } in items
    {
        webagent_issue_reporting::system::report(webagent_issue_reporting::system::Report {
            source: "a host check",
            feature: "Broker",
            kind: "bug",
            priority: if high { "high" } else { "normal" },
            place,
            cause,
            // Each job is its own occurrence.
            sighting: meta["job_id"].as_str().unwrap_or("").to_owned(),
            meta,
            owner: webagent_issue_reporting::system::Owner::System,
            open: webagent_issue_reporting::Open::AtOnce,
        });
    }
    // The reports are queued in memory before this row is written; a failed write files them again next time.
    if next != memory {
        let stamp = i64::try_from(crate::now()).unwrap_or(i64::MAX);
        alerts::remember(pool, MEMORY_KEY, &next.to_value(), stamp).await?;
    }
    Ok(())
}

/// Seconds between reads of the audit copy's status (one small file and one memory row).
#[cfg(all(feature = "administrator", unix))]
const AUDIT_COPY_SECONDS: u64 = 300;

/// One pass over the status of the host's protected copy of account events: it alerts and files
/// an issue when a run had a problem or good runs are missing.
#[cfg(all(feature = "administrator", unix))]
async fn check_audit_copy(
    pool: &sqlx::SqlitePool,
    path: &std::path::Path,
    now: u64,
) -> anyhow::Result<()> {
    use tokio::io::AsyncReadExt;
    use webagent_administration::audit_copy::{self, Found, Memory, MAX_BYTES, MEMORY_KEY};
    use webagent_notifications::alerts;
    let read = async {
        let file = tokio::fs::File::open(path).await?;
        let mut text = Vec::new();
        file.take(MAX_BYTES + 1).read_to_end(&mut text).await?;
        std::io::Result::Ok(text)
    };
    let found = match read.await {
        Ok(text) if text.len() as u64 <= MAX_BYTES => {
            audit_copy::parse(&text, now).map_or(Found::Unreadable, Found::Status)
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Found::Missing,
        _ => Found::Unreadable,
    };
    let memory = Memory::from_value(alerts::memory(pool, MEMORY_KEY).await?.as_ref());
    let decision = audit_copy::decide(&found, &memory, now);
    let stamp = i64::try_from(now).unwrap_or(i64::MAX);
    for (kind, detail) in decision.alerts {
        // Filed whatever the alert settings say (docs/issue-reporting.md, "System failures").
        webagent_issue_reporting::system::report_host("protected copy of account events", &detail);
        if let Some(mut alert) = alerts::single(&alerts::Config::live(), kind) {
            alert.detail = Some(detail);
            alerts::deliver(pool, &alert, stamp).await?;
        }
    }
    // Remember only after the alerts are recorded: a failed write retries on the next pass.
    if decision.memory != memory {
        alerts::remember(pool, MEMORY_KEY, &decision.memory.to_value(), stamp).await?;
    }
    Ok(())
}

/// Seconds between reads of the build queue hold (one cached dashboard read from the broker).
#[cfg(all(feature = "administrator", unix))]
const QUEUE_HOLD_SECONDS: u64 = 60;

#[cfg(not(all(feature = "administrator", unix)))]
pub(crate) async fn watch(_app: App) {}

#[cfg(all(feature = "administrator", unix))]
async fn check(
    app: &App,
    thresholds: webagent_administration::supply_chain::Thresholds,
) -> anyhow::Result<()> {
    use webagent_administration::supply_chain::{self, Memory, MEMORY_KEY};
    use webagent_notifications::alerts;
    if !webagent_administration::tools::installed() {
        return Ok(());
    }
    let mut caller = app.clone();
    caller.store = app
        .store
        .for_user(&super::host_admin::watch_administrator(app).await?)
        .await?;
    // A broker that cannot be reached decides nothing; a refused report counts as failed.
    let output = webagent_administration_host::dashboard::supply_chain(
        &crate::tools::administrator::Host(&caller),
    )
    .await
    .map_err(|error| anyhow::anyhow!(error.1))?;
    let report = supply_chain::parse(&output).unwrap_or(supply_chain::Report {
        available: false,
        reason: Some("malformed".into()),
        status: None,
        scanned_at: None,
        checked_at: None,
        failed_at: None,
        error: None,
        release: None,
        targets: std::collections::BTreeMap::new(),
        ui_libraries: None,
    });
    let pool = &app.store.app_pool;
    let memory = Memory::from_value(alerts::memory(pool, MEMORY_KEY).await?.as_ref());
    let decision = supply_chain::decide(&report, thresholds, now(), &memory);
    let config = alerts::Config::live();
    let stamp = i64::try_from(crate::now()).unwrap_or(i64::MAX);
    let mut raised = Vec::new();
    if decision.new_findings > 0 {
        if let Some(mut alert) = alerts::single(&config, "supply_chain_fixable") {
            alert.count = u32::try_from(decision.new_findings).unwrap_or(u32::MAX);
            alert.detail.clone_from(&decision.detail);
            raised.push(alert);
        }
    }
    if decision.failed {
        // Filed whatever the alert settings say (docs/issue-reporting.md, "System failures").
        webagent_issue_reporting::system::report_host("dependency scan failed", "");
        if let Some(mut alert) = alerts::single(&config, "supply_chain_failed") {
            alert.detail.clone_from(&decision.detail);
            raised.push(alert);
        }
    }
    if decision.stale {
        if let Some(mut alert) = alerts::single(&config, "supply_chain_stale") {
            alert.count = u32::try_from(thresholds.stale_days).unwrap_or(u32::MAX);
            raised.push(alert);
        }
    }
    for alert in &raised {
        alerts::deliver(pool, alert, stamp).await?;
    }
    // Remember only after the alerts are recorded: a failed write retries on the next pass.
    if decision.memory != memory {
        alerts::remember(pool, MEMORY_KEY, &decision.memory.to_value(), stamp).await?;
    }
    Ok(())
}

/// One pass over the nightly opt-in test summary: alert once per new set of failed tests.
#[cfg(all(feature = "administrator", unix))]
async fn check_opt_in(app: &App) -> anyhow::Result<()> {
    use webagent_administration::opt_in_tests::{self, Memory, MEMORY_KEY};
    use webagent_notifications::alerts;
    if !webagent_administration::tools::installed() {
        return Ok(());
    }
    let mut caller = app.clone();
    caller.store = app
        .store
        .for_user(&super::host_admin::watch_administrator(app).await?)
        .await?;
    // A broker that cannot be reached, or a refused report, decides nothing.
    let output = webagent_administration_host::dashboard::opt_in_tests(
        &crate::tools::administrator::Host(&caller),
    )
    .await
    .map_err(|error| anyhow::anyhow!(error.1))?;
    let report = opt_in_tests::parse(&output)?;
    let pool = &app.store.app_pool;
    let memory = Memory::from_value(alerts::memory(pool, MEMORY_KEY).await?.as_ref());
    let decision = opt_in_tests::decide(&report, &memory);
    let stamp = i64::try_from(crate::now()).unwrap_or(i64::MAX);
    if let Some(detail) = decision.alert {
        // Filed whatever the alert settings say (docs/issue-reporting.md, "System failures").
        webagent_issue_reporting::system::report_host("nightly tests failed", &detail);
        if let Some(mut alert) = alerts::single(&alerts::Config::live(), "opt_in_tests_failed") {
            alert.detail = Some(detail);
            alerts::deliver(pool, &alert, stamp).await?;
        }
    }
    // Remember only after the alert is recorded: a failed write retries on the next pass.
    if decision.memory != memory {
        alerts::remember(pool, MEMORY_KEY, &decision.memory.to_value(), stamp).await?;
    }
    Ok(())
}

/// One pass over the build queue: alert once per uncertain release that holds it past the wait.
#[cfg(all(feature = "administrator", unix))]
async fn check_queue_hold(app: &App) -> anyhow::Result<()> {
    use webagent_administration::queue_hold::{self, Memory, MEMORY_KEY};
    use webagent_notifications::alerts;
    if !webagent_administration::tools::installed() {
        return Ok(());
    }
    let mut caller = app.clone();
    caller.store = app
        .store
        .for_user(&super::host_admin::watch_administrator(app).await?)
        .await?;
    // A broker that cannot be reached, or a refused feed, decides nothing.
    let output = webagent_administration_host::dashboard::queue_hold(
        &crate::tools::administrator::Host(&caller),
    )
    .await
    .map_err(|error| anyhow::anyhow!(error.1))?;
    let hold = queue_hold::parse(&output)?;
    let pool = &app.store.app_pool;
    let memory = Memory::from_value(alerts::memory(pool, MEMORY_KEY).await?.as_ref());
    #[allow(clippy::cast_precision_loss)]
    let decision = queue_hold::decide(hold.as_ref(), &memory, crate::now() as f64);
    let stamp = i64::try_from(crate::now()).unwrap_or(i64::MAX);
    if let Some(detail) = decision.alert {
        if let Some(mut alert) = alerts::single(&alerts::Config::live(), "broker_queue_held") {
            alert.detail = Some(detail);
            alerts::deliver(pool, &alert, stamp).await?;
        }
    }
    // Remember only after the alert is recorded: a failed write retries on the next pass.
    if decision.memory != memory {
        alerts::remember(pool, MEMORY_KEY, &decision.memory.to_value(), stamp).await?;
    }
    Ok(())
}

#[cfg(all(test, feature = "administrator"))]
mod tests {
    use axum::body::Body;
    use axum::http::{Request, StatusCode};
    use serde_json::{json, Value};
    use tower::ServiceExt;
    use webagent_access_host_storage::AccessRepositoryStore;
    use webagent_accounts_host::AccountsStore;

    #[cfg(unix)]
    #[tokio::test]
    async fn the_audit_copys_status_becomes_administrator_alerts() {
        use webagent_notifications::alerts;
        let pool = sqlx::sqlite::SqlitePoolOptions::new()
            .max_connections(1)
            .connect("sqlite::memory:")
            .await
            .unwrap();
        alerts::schema(&pool).await.unwrap();
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("audit-copy.json");
        let now = 1_800_000_000;
        let kinds = || async {
            sqlx::query_scalar::<_, String>("SELECT kind FROM admin_alerts ORDER BY id")
                .fetch_all(&pool)
                .await
                .unwrap()
        };
        // No program on this host: nothing.
        super::check_audit_copy(&pool, &path, now).await.unwrap();
        assert!(kinds().await.is_empty());
        let status = json!({"version":1,"ran_at":now,"last_good":now,
            "last_problem":{"at":now - 900,"problems":["older_database"]}});
        std::fs::write(&path, status.to_string()).unwrap();
        for _ in 0..2 {
            super::check_audit_copy(&pool, &path, now).await.unwrap();
        }
        assert_eq!(kinds().await, ["audit_copy_failed"]);
        // A status that is too large, and one that is gone.
        std::fs::write(&path, " ".repeat(5000) + &status.to_string()).unwrap();
        super::check_audit_copy(&pool, &path, now).await.unwrap();
        std::fs::remove_file(&path).unwrap();
        for later in [300, 600, 900] {
            super::check_audit_copy(&pool, &path, now + later)
                .await
                .unwrap();
            assert_eq!(kinds().await, ["audit_copy_failed"]);
        }
        super::check_audit_copy(&pool, &path, now + 1200)
            .await
            .unwrap();
        assert_eq!(kinds().await, ["audit_copy_failed", "audit_copy_stale"]);
    }

    #[tokio::test]
    async fn route_is_hidden_from_everyone_but_administrators() {
        let (_root, app) = crate::runtime_tests::fixture().await;
        let request = |token: Option<&str>| {
            let mut builder = Request::builder().uri("/api/v3/admin/supply-chain");
            if let Some(token) = token {
                builder = builder.header("cookie", format!("v3_session={token}"));
            }
            builder.body(Body::empty()).unwrap()
        };
        let signed_out = crate::router(app.clone())
            .oneshot(request(None))
            .await
            .unwrap();
        assert_eq!(signed_out.status(), StatusCode::UNAUTHORIZED);

        let admin = crate::runtime_tests::new_cookie();
        app.store
            .put_account_doc(
                &format!("auth:{}", crate::digest(&json!(admin))),
                &json!({"csrf":"fixture","expires":crate::now()+3600,"generation":"fixture-generation"}),
            )
            .await
            .unwrap();
        let allowed = crate::router(app.clone())
            .oneshot(request(Some(&admin)))
            .await
            .unwrap();
        assert_eq!(allowed.status(), StatusCode::OK);
        let body = axum::body::to_bytes(allowed.into_body(), 65536)
            .await
            .unwrap();
        let value: Value = serde_json::from_slice(&body).unwrap();
        // No broker in the fixture: the card shows the state, never fake zero counts.
        assert_eq!(value["schema_version"], 1);
        assert!(matches!(
            value["state"].as_str(),
            Some("unavailable" | "failed")
        ));

        let member = app
            .store
            .create_user_account("supply-chain-member", "fixture-only-password-hash")
            .await
            .unwrap();
        let user_id = member["user_id"].as_str().unwrap();
        app.store
            .update_account_access(user_id, 1, crate::access::AccountStatus::Active, "free")
            .await
            .unwrap();
        let account = app.store.account_by_id(user_id).await.unwrap().unwrap();
        let token = crate::runtime_tests::new_cookie();
        app.store
            .put_account_doc(
                &format!("auth:{}", crate::digest(&json!(token))),
                &json!({"csrf":"fixture","expires":crate::now()+3600,
                "generation":account["generation"],"user_id":user_id}),
            )
            .await
            .unwrap();
        let hidden = crate::router(app.clone())
            .oneshot(request(Some(&token)))
            .await
            .unwrap();
        assert_eq!(hidden.status(), StatusCode::NOT_FOUND);
        // The opt-in tests card's route answers the same way: 401 signed out, 404 to a member,
        // and a state (never fake results) to an administrator without a broker.
        let opt_in = |token: Option<&str>| {
            let mut builder = Request::builder().uri("/api/v3/admin/opt-in-tests");
            if let Some(token) = token {
                builder = builder.header("cookie", format!("v3_session={token}"));
            }
            builder.body(Body::empty()).unwrap()
        };
        let signed_out = crate::router(app.clone())
            .oneshot(opt_in(None))
            .await
            .unwrap();
        assert_eq!(signed_out.status(), StatusCode::UNAUTHORIZED);
        let member = crate::router(app.clone())
            .oneshot(opt_in(Some(&token)))
            .await
            .unwrap();
        assert_eq!(member.status(), StatusCode::NOT_FOUND);
        let allowed = crate::router(app)
            .oneshot(opt_in(Some(&admin)))
            .await
            .unwrap();
        assert_eq!(allowed.status(), StatusCode::OK);
        let body = axum::body::to_bytes(allowed.into_body(), 65536)
            .await
            .unwrap();
        let value: Value = serde_json::from_slice(&body).unwrap();
        assert!(matches!(
            value["state"].as_str(),
            Some("unavailable" | "unreadable")
        ));
    }
}
