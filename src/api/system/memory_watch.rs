//! MEMORY-BOUND (API memory build M1): the administrator's release of this API process's free
//! allocator memory, and the watch that raises one `memory_high` alert when a container's
//! program memory stays near its limit. Numbers only; nothing about accounts.
use super::*;
#[cfg(test)]
use crate::store::StoreRootExt;
#[cfg(test)]
use webagent_access_host_storage::AccessRepositoryStore;
use webagent_system::memory::{self, Change, Watch};

/// How often the watch samples the two containers.
const WATCH_SECONDS: u64 = 15;
/// A loop's counters row older than this is stale; the loop container is then not judged.
const LOOP_ROW_STALE_SECONDS: u64 = 60;

/// `POST /api/v3/admin/system/memory/release`: give this API process's free allocator memory
/// back to the system (`malloc_trim(0)`) and report program memory and the allocator's figures
/// before and after. Administrator only (the parent router and `credential_routes`); never run
/// automatically.
pub(super) async fn release(State(_app): State<App>) -> Api {
    let report = tokio::task::spawn_blocking(memory::release_free)
        .await
        .map_err(anyhow::Error::from)?;
    Ok(Json(report))
}

/// The loop container's (program memory, limit) from the freshest loop counters row; `None`
/// when no row is younger than [`LOOP_ROW_STALE_SECONDS`] or none carries both numbers.
pub(super) fn loop_sample(rows: &[Value], now: u64) -> Option<(u64, u64)> {
    rows.iter()
        .filter_map(|counters| {
            let report = &counters["memory"];
            let at = report["at"].as_u64()?;
            if now.saturating_sub(at) > LOOP_ROW_STALE_SECONDS {
                return None;
            }
            let container = &report["container"];
            Some((at, container["anon"].as_u64()?, container["max"].as_u64()?))
        })
        .max_by_key(|(at, _, _)| *at)
        .map(|(_, anon, max)| (anon, max))
}

/// Every loop's counters row, parsed; unreadable rows are left out.
async fn loop_rows(app: &App) -> Vec<Value> {
    sqlx::query_scalar::<_, Option<String>>("SELECT counters FROM loop_members")
        .fetch_all(&app.store.app_pool)
        .await
        .unwrap_or_default()
        .into_iter()
        .flatten()
        .filter_map(|text| serde_json::from_str(&text).ok())
        .collect()
}

/// Record one `memory_high` alert for `container`, when the kind is switched on.
async fn raise(app: &App, container: &str, (anon, max): (u64, u64)) {
    use webagent_notifications::alerts;
    let config = alerts::Config::live();
    let Some(mut alert) = alerts::single(&config, "memory_high") else {
        return;
    };
    alert.detail = Some(format!(
        "{container} container: program memory {} MiB of its {} MiB limit",
        anon >> 20,
        max >> 20
    ));
    let stamp = i64::try_from(crate::now()).unwrap_or(i64::MAX);
    if let Err(error) = alerts::deliver(&app.store.app_pool, &alert, stamp).await {
        tracing::warn!(error = %error, "memory alert not recorded");
    }
}

/// MEMORY-BOUND M1b: the automatic release of kept free memory, one task per process (API and
/// each loop; the first caller in a process starts it). It sleeps `interval_seconds` between
/// checks and runs each check off the async executor, waiting for it, so two releases never
/// overlap and none runs on a request's path.
pub(crate) async fn auto_release(stop: tokio_util::sync::CancellationToken) {
    let setting = memory::auto_release();
    if !setting.enabled || !memory::claim_auto_release_task() {
        return;
    }
    let mut releaser = memory::Releaser::default();
    loop {
        tokio::select! {
            () = stop.cancelled() => return,
            () = tokio::time::sleep(std::time::Duration::from_secs(setting.interval_seconds)) => {}
        }
        let now = crate::now();
        releaser = match tokio::task::spawn_blocking(move || {
            memory::auto_release_step(&mut releaser, now);
            releaser
        })
        .await
        {
            Ok(releaser) => releaser,
            Err(_) => return,
        };
    }
}

/// The API process's memory watch: every [`WATCH_SECONDS`], this container's program memory
/// from its own cgroup files and the loop container's from a fresh loop counters row, each
/// against its limit with the rule in `config/system/capacity.json`. A missing or stale
/// number raises nothing (`Watch::observe`).
pub(crate) async fn watch(app: App) {
    let (mut api, mut loops) = (Watch::default(), Watch::default());
    loop {
        tokio::select! {
            () = app.stop.cancelled() => return,
            () = tokio::time::sleep(std::time::Duration::from_secs(WATCH_SECONDS)) => {}
        }
        let rule = super::capacity::memory_rule();
        let now = crate::now();
        let own = tokio::task::spawn_blocking(memory::container)
            .await
            .ok()
            .and_then(|container| Some((container.anon?, container.max?)));
        let from_loops = loop_sample(&loop_rows(&app).await, now);
        for (name, watch, sample) in [("API", &mut api, own), ("Loop", &mut loops, from_loops)] {
            if let (Some(Change::Raise), Some(sample)) = (watch.observe(sample, now, rule), sample)
            {
                raise(&app, name, sample).await;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// No row, a stale row or a row without both numbers is no sample, never zero.
    #[test]
    fn the_loop_sample_comes_only_from_a_fresh_complete_row() {
        let row = |at: u64, anon: Value| json!({"memory": {"at": at, "container": {"anon": anon, "max": 8000}}});
        assert_eq!(loop_sample(&[], 1000), None);
        assert_eq!(loop_sample(&[row(900, json!(7000))], 1000), None);
        assert_eq!(loop_sample(&[row(990, Value::Null)], 1000), None);
        assert_eq!(loop_sample(&[json!({"kept_copies": {}})], 1000), None);
        assert_eq!(
            loop_sample(&[row(900, json!(7900)), row(995, json!(7000))], 1000),
            Some((7000, 8000))
        );
    }

    /// The release is an administrator route: an ordinary active account with a valid sign-in
    /// and CSRF token is refused, and so is a request without a sign-in.
    #[tokio::test]
    async fn the_memory_release_refuses_a_non_administrator() {
        use axum::{body::Body, http::Request, http::StatusCode};
        use tower::ServiceExt;
        use webagent_accounts_host::AccountsStore;
        let (_root, app) = crate::runtime_tests::fixture().await;
        let account = app
            .store
            .create_user_account("member-memory", "fixture-only-password-hash")
            .await
            .unwrap();
        let id = account["user_id"].as_str().unwrap().to_owned();
        app.store
            .update_account_access(
                &id,
                1,
                crate::access::AccountStatus::Active,
                app.store.full_user_tier().await,
            )
            .await
            .unwrap();
        let generation = app.store.account_by_id(&id).await.unwrap().unwrap()["generation"].clone();
        let token = crate::runtime_tests::new_cookie();
        app.store
            .put_account_doc(
                &format!("auth:{}", crate::digest(&json!(token))),
                &json!({"user_id":id,"generation":generation,"csrf":"fixture-csrf",
                    "expires":crate::now()+3600}),
            )
            .await
            .unwrap();
        let request = |cookie: Option<String>| {
            let mut builder = Request::builder()
                .method("POST")
                .uri("/api/v3/admin/system/memory/release")
                .header("content-type", "application/json")
                .header("x-csrf-token", "fixture-csrf");
            if let Some(cookie) = cookie {
                builder = builder.header("cookie", cookie);
            }
            builder.body(Body::from("{}")).unwrap()
        };
        let member = crate::router(app.clone())
            .oneshot(request(Some(format!("v3_session={token}"))))
            .await
            .unwrap();
        assert_eq!(member.status(), StatusCode::FORBIDDEN);
        let anonymous = crate::router(app).oneshot(request(None)).await.unwrap();
        assert_eq!(anonymous.status(), StatusCode::UNAUTHORIZED);
    }
}
