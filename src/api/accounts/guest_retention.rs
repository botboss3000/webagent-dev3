//! Guest retention (`docs/guest-accounts.md`, "Retention"): each guest has one
//! `account_due` row (`guest_expiry`); the API's minute pass visits only the guests whose row is
//! due, deletes their expired chats the way the Sessions page does, and removes a guest once it
//! has no chat left. Rules: `webagent_accounts::guest_retention`.
use crate::store::session::ChatSessionStoreExt;
use crate::store::StoreRootExt;
use crate::*;
use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use webagent_access_host_storage::AccessRepositoryStore;
#[cfg(test)]
use webagent_access_host_storage::AccountsInit;
use webagent_accounts::guest_retention::{self as rules, GuestChat, GUEST_EXPIRY_DUE};

/// Guests one deleting pass visits, so a pass stays short.
const BATCH: usize = 25;
/// Guests one dry run reports on at most (in batches of [`BATCH`]).
const DRY_RUN_LIMIT: usize = 2_000;
/// A dry run deletes nothing, so the same guests stay due: it reports at most this often.
const DRY_RUN_EVERY: u64 = 3_600;
/// A guest whose visit failed is tried again this much later (seconds).
const RETRY: u64 = 3_600;
const DAY: u64 = 86_400;

/// Sign-in records one step of the ended sign-in sweep reads at most, and the seconds between
/// steps: at most 500 decrypts every 10 minutes, a full sweep of a few thousand records an hour.
const SIGN_IN_BATCH: u32 = 500;
const SIGN_IN_EVERY: u64 = 600;
/// When the sweep last stepped, and the key it continues after (empty: from the start).
static SIGN_IN_SWEEP: std::sync::Mutex<(u64, String)> = std::sync::Mutex::new((0, String::new()));

/// Whether this process gave the guests without a row one (once per process start).
static BACKFILLED: AtomicBool = AtomicBool::new(false);
/// When this process last wrote a dry-run report.
static LAST_DRY_RUN: AtomicU64 = AtomicU64::new(0);

/// A new guest's first visit, a day after creation (the shortest retention there is).
pub(crate) async fn guest_created(app: &App, user: &str, now: u64) -> anyhow::Result<()> {
    webagent_engine::due::earlier(
        &app.store.app_pool,
        user,
        GUEST_EXPIRY_DUE,
        now.saturating_add(DAY),
    )
    .await
}

/// Gives every guest without a visit one now: guests from before this pass existed, and any
/// whose creation's row was lost. Candidates come from plain columns (a guest's username is
/// its id); each visit re-checks the record before changing anything.
async fn backfill(app: &App, now: u64) -> anyhow::Result<u64> {
    Ok(sqlx::query(
        "INSERT OR IGNORE INTO account_due(user_id,kind,next_due_at) SELECT user_id,?,? \
         FROM user_accounts WHERE username=user_id AND is_test_account=0 AND user_id<>'admin'",
    )
    .bind(GUEST_EXPIRY_DUE)
    .bind(i64::try_from(now).unwrap_or(i64::MAX))
    .execute(&app.store.app_pool)
    .await?
    .rows_affected())
}

/// The same rule `/health/ready` uses: serving, every database answers and the loops are live.
async fn healthy(app: &App) -> bool {
    app.ready.load(Ordering::Acquire) && matches!(app.store.loops_ready().await, Ok(Some(_)))
}

/// What one pass did (or, in a dry run, would do).
#[derive(Default)]
struct Report {
    visited: usize,
    chats: usize,
    chat_guests: Vec<String>,
    accounts: Vec<String>,
    failed: usize,
}

/// One pass at `now`, from the API's minute scheduler. Skipped while the app is not healthy.
/// With `request_limits.guest_expiry_dry_run` it only reports, at most hourly, over every due
/// guest; otherwise it deletes for up to [`BATCH`] due guests.
pub(crate) async fn pass(app: &App, now: u64) -> anyhow::Result<()> {
    if !healthy(app).await {
        return Ok(());
    }
    if !BACKFILLED.swap(true, Ordering::AcqRel) {
        match backfill(app, now).await {
            Ok(added) if added > 0 => tracing::info!(added, "Guest expiry visits added"),
            Ok(_) => {}
            Err(error) => {
                BACKFILLED.store(false, Ordering::Release);
                return Err(error);
            }
        }
    }
    prune(app, now).await;
    let dry_run = crate::request_limits::limits(app).guest_expiry_dry_run;
    if dry_run {
        if now
            < LAST_DRY_RUN
                .load(Ordering::Acquire)
                .saturating_add(DRY_RUN_EVERY)
        {
            return Ok(());
        }
        LAST_DRY_RUN.store(now, Ordering::Release);
    }
    run(app, now, dry_run, true).await.map(|_| ())
}

/// The pass's bounded clean-up (`docs/guest-accounts.md`, "Creation log"): one batch of the
/// guest creation log past `request_limits.guest_log_days` folded into daily counts, and every
/// [`SIGN_IN_EVERY`] one step of the sweep that removes ended sign-in records. Failures are
/// logged and tried again on a later pass.
async fn prune(app: &App, now: u64) {
    let limits = crate::request_limits::limits(app);
    let accounts = app.store.accounts_repository();
    match accounts
        .prune_guest_log(limits.guest_log_days, limits.guest_log_count_days, now)
        .await
    {
        Ok(0) => {}
        Ok(removed) => tracing::info!(removed, "Guest creation log pruned"),
        Err(error) => tracing::warn!(%error, "Guest creation log prune failed"),
    }
    let after = {
        let mut sweep = SIGN_IN_SWEEP.lock().unwrap_or_else(|e| e.into_inner());
        if now < sweep.0.saturating_add(SIGN_IN_EVERY) {
            return;
        }
        sweep.0 = now;
        sweep.1.clone()
    };
    match accounts
        .prune_ended_sign_ins(&after, SIGN_IN_BATCH, now)
        .await
    {
        Ok((deleted, next)) => {
            SIGN_IN_SWEEP.lock().unwrap_or_else(|e| e.into_inner()).1 = next.unwrap_or_default();
            if deleted > 0 {
                tracing::info!(deleted, "Ended sign-in records removed");
            }
        }
        Err(error) => tracing::warn!(%error, "Ended sign-in sweep failed"),
    }
}

/// Visit the due guests (stopping between batches when `watch_health` finds the app
/// unhealthy), then remove the deleted guests' sign-ins; logs the summary, and audits it for a
/// dry run (each deletion audits itself). Returns the summary.
async fn run(app: &App, now: u64, dry_run: bool, watch_health: bool) -> anyhow::Result<Value> {
    let limits = crate::request_limits::limits(app);
    let mut due = webagent_engine::due::passed(&app.store.app_pool, GUEST_EXPIRY_DUE, now).await?;
    due.truncate(if dry_run { DRY_RUN_LIMIT } else { BATCH });
    let mut report = Report::default();
    for batch in due.chunks(BATCH) {
        if watch_health && !healthy(app).await {
            break;
        }
        for guest in batch {
            report.visited += 1;
            if let Err(error) = visit(app, guest, &limits, now, dry_run, &mut report).await {
                report.failed += 1;
                tracing::warn!(%error, "Guest expiry visit failed; trying again later");
                if !dry_run {
                    webagent_engine::due::set(
                        &app.store.app_pool,
                        guest,
                        GUEST_EXPIRY_DUE,
                        Some(now.saturating_add(RETRY)),
                    )
                    .await?;
                }
            }
        }
    }
    let gone: HashSet<String> = report.accounts.iter().cloned().collect();
    let sign_ins = if dry_run {
        0
    } else {
        app.store
            .accounts_repository()
            .delete_sign_ins(&gone)
            .await?
    };
    let summary = json!({"dry_run":dry_run,"visited":report.visited,"chats":report.chats,
        "chat_guests":report.chat_guests,"accounts":report.accounts,"sign_ins":sign_ins,
        "failed":report.failed});
    if report.visited > 0 {
        tracing::info!(%summary, "Guest expiry pass");
        if dry_run {
            app.store
                .accounts_repository()
                .audit_guest_retention("guest_expiry_dry_run", &summary)
                .await?;
        }
    }
    Ok(summary)
}

/// One guest's chats: session id and its retention, newest message (or creation) first used.
/// Sub-agent sessions go with their parent, so only those whose parent is gone count alone.
async fn chats(app: &App, store: &Store) -> anyhow::Result<Vec<(String, GuestChat)>> {
    let facts = store
        .session_facts()
        .await
        .ok_or_else(|| anyhow::anyhow!("Session facts unavailable"))?;
    let live: HashSet<&str> = facts
        .iter()
        .filter(|fact| fact.status.as_deref() != Some("deleted"))
        .map(|fact| fact.id.as_str())
        .collect();
    let last: HashMap<String, i64> =
        sqlx::query_as("SELECT session_id,MAX(created_at) FROM chat GROUP BY session_id")
            .fetch_all(&store.pool)
            .await?
            .into_iter()
            .collect();
    let mut days: HashMap<String, u32> = HashMap::new();
    let mut chats = Vec::new();
    for fact in &facts {
        if !live.contains(fact.id.as_str())
            || fact
                .parent_id
                .as_deref()
                .is_some_and(|parent| live.contains(parent))
        {
            continue;
        }
        let agent = fact.agent_id.as_deref().unwrap_or("shared_default");
        let retention_days = match days.get(agent) {
            Some(known) => *known,
            None => {
                let found = crate::api::embed::guest_retention_days(app, agent).await?;
                days.insert(agent.to_owned(), found);
                found
            }
        };
        let used = last
            .get(&fact.id)
            .copied()
            .unwrap_or(0)
            .max(fact.created_at);
        chats.push((
            fact.id.clone(),
            GuestChat {
                last_used: u64::try_from(used).unwrap_or(0),
                retention_days,
            },
        ));
    }
    Ok(chats)
}

/// Visit one due guest: delete its expired chats, then the guest once none is left, or set its
/// next visit. A record that is no longer a plain guest (upgraded, a test account, gone) loses
/// its row and is never touched.
async fn visit(
    app: &App,
    guest: &str,
    limits: &webagent_accounts::RequestLimits,
    now: u64,
    dry_run: bool,
    report: &mut Report,
) -> anyhow::Result<()> {
    let pool = &app.store.app_pool;
    let repo = app.store.accounts_repository();
    let Some(created_at) = repo.guest_created_at(guest, now).await? else {
        if !dry_run {
            webagent_engine::due::set(pool, guest, GUEST_EXPIRY_DUE, None).await?;
        }
        return Ok(());
    };
    let store = app.store.for_user(guest).await?;
    let chats = chats(app, &store).await?;
    let plan = rules::visit(
        &chats.iter().map(|(_, chat)| *chat).collect::<Vec<_>>(),
        created_at,
        limits.default_guest_retention_days,
        now,
    );
    if dry_run {
        report.chats += plan.expired.len();
        if !plan.expired.is_empty() {
            report.chat_guests.push(guest.to_owned());
        }
        if plan.delete_account {
            report.accounts.push(guest.to_owned());
        }
        return Ok(());
    }
    let mut scoped = app.clone();
    scoped.store = store;
    let mut deleted = Vec::new();
    for at in &plan.expired {
        let sid = &chats[*at].0;
        crate::api::storage_cleanup::delete_session(&scoped, sid)
            .await
            .map_err(|error| anyhow::anyhow!("Chat not deleted: {}", error.1))?;
        deleted.push(sid.clone());
    }
    drop(scoped);
    report.chats += deleted.len();
    if !deleted.is_empty() {
        report.chat_guests.push(guest.to_owned());
        repo.audit_guest_retention(
            "guest_chats_expired",
            &json!({"user_id":guest,"chats":deleted.len(),"session_ids":deleted}),
        )
        .await?;
    }
    if !plan.delete_account {
        return webagent_engine::due::set(pool, guest, GUEST_EXPIRY_DUE, plan.next_due).await;
    }
    // Checked again just before anything of the account itself goes (an upgrade meanwhile).
    if repo.guest_created_at(guest, now).await?.is_none() {
        return webagent_engine::due::set(pool, guest, GUEST_EXPIRY_DUE, None).await;
    }
    let memberships = app.store.remove_account_memberships(guest).await?;
    sqlx::query("DELETE FROM agent_users WHERE user_id=?")
        .bind(guest)
        .execute(pool)
        .await?;
    let widget_tokens = crate::api::embed::forget_visitor(app, guest).await?;
    let details = json!({"chats":deleted.len(),"session_ids":deleted,
        "memberships":memberships,"widget_tokens":widget_tokens});
    if repo.delete_guest(guest, &details).await? == webagent_accounts::GuestDeletion::Deleted {
        report.accounts.push(guest.to_owned());
        app.store.remove_account_files(guest).await?;
    }
    webagent_engine::due::remove_account(pool, guest).await
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::session::ChatSessionStoreExt;
    use axum::http::HeaderMap;

    /// A new app guest from a fresh browser: its id and sign-in cookie.
    async fn new_guest(app: &App) -> (String, String) {
        let response = crate::registration::guest_login(
            State(app.clone()),
            None,
            HeaderMap::new(),
            Json(json!({})),
        )
        .await
        .unwrap();
        let cookie = response.headers()["set-cookie"]
            .to_str()
            .unwrap()
            .to_owned();
        let token = cookie.split(';').next().unwrap()["v3_session=".len()..].to_owned();
        let doc = app
            .store
            .get(&format!("auth:{}", digest(&json!(token))))
            .await
            .unwrap()
            .unwrap();
        (doc["user_id"].as_str().unwrap().to_owned(), cookie)
    }

    /// A chat of `user` whose newest message was sent at `at`.
    async fn chat_used_at(app: &App, user: &str, at: u64) -> String {
        let mut scoped = app.clone();
        scoped.store = app.store.for_user(user).await.unwrap();
        let sid = crate::runtime_tests::conversation(&scoped).await;
        sqlx::query(
            "INSERT INTO chat(id,session_id,run_id,role,content,created_at) \
             VALUES(?,?,'r','user',x'00',?)",
        )
        .bind(uuid())
        .bind(&sid)
        .bind(i64::try_from(at).unwrap())
        .execute(&scoped.store.pool)
        .await
        .unwrap();
        sid
    }

    async fn due_at(app: &App, user: &str) -> Option<u64> {
        webagent_engine::due::all(&app.store.app_pool)
            .await
            .unwrap()
            .into_iter()
            .find(|(id, kind, _)| id == user && kind == GUEST_EXPIRY_DUE)
            .map(|(_, _, at)| at)
    }

    async fn exists(app: &App, user: &str) -> bool {
        app.store
            .accounts_repository()
            .account_exists(user)
            .await
            .unwrap()
    }

    #[tokio::test]
    async fn guests_expire_after_their_last_chat_and_others_are_never_touched() {
        let (root, app) = crate::runtime_tests::fixture().await;
        app.store.set_registration_policy("open").unwrap();
        let start = now();
        // The cookie lasts the onboarding agent's retention (the app default, 30 days).
        let (idle, cookie) = new_guest(&app).await;
        assert!(cookie.contains("Max-Age=2592000"), "{cookie}");
        assert_eq!(due_at(&app, &idle).await, Some(start + DAY));
        let (active, _) = new_guest(&app).await;
        let (chatless, _) = new_guest(&app).await;
        let (upgraded, _) = new_guest(&app).await;
        let repo = app.store.accounts_repository();
        let generation = app.store.account_by_id(&upgraded).await.unwrap().unwrap()["generation"]
            .as_str()
            .unwrap()
            .to_owned();
        repo.upgrade_guest(
            &upgraded,
            &generation,
            "kept-member",
            &"h".repeat(40),
            "Kept",
            access::initial_user_access(),
        )
        .await
        .unwrap();
        let tester = repo
            .create_test_guest_account(access::initial_guest_access())
            .await
            .unwrap()["user_id"]
            .as_str()
            .unwrap()
            .to_owned();
        webagent_engine::due::set(&app.store.app_pool, &tester, GUEST_EXPIRY_DUE, Some(start))
            .await
            .unwrap();
        // The idle guest has two chats; one was used again 20 days later.
        let old = chat_used_at(&app, &idle, start).await;
        let recent = chat_used_at(&app, &idle, start + 20 * DAY).await;
        chat_used_at(&app, &active, start + 25 * DAY).await;
        // Backfill gives a lost row back to the guests only (not the upgraded or test account).
        sqlx::query("DELETE FROM account_due WHERE user_id=?")
            .bind(&chatless)
            .execute(&app.store.app_pool)
            .await
            .unwrap();
        assert_eq!(backfill(&app, start).await.unwrap(), 1);
        assert_eq!(due_at(&app, &chatless).await, Some(start));
        let day31 = start + 31 * DAY;
        for user in [&idle, &active, &chatless, &upgraded] {
            webagent_engine::due::set(&app.store.app_pool, user, GUEST_EXPIRY_DUE, Some(start))
                .await
                .unwrap();
        }

        // A dry run reports and changes nothing.
        let report = run(&app, day31, true, false).await.unwrap();
        assert_eq!(report["chats"], 1);
        assert_eq!(report["accounts"], json!([chatless.clone()]));
        assert!(exists(&app, &chatless).await);
        assert_eq!(due_at(&app, &idle).await, Some(start));

        // Day 31: the idle guest's first chat goes, the account stays for its newer chat; the
        // chatless guest (30 days old) goes; the active guest and the others stay.
        let report = run(&app, day31, false, false).await.unwrap();
        assert_eq!(report["chats"], 1);
        assert_eq!(report["accounts"], json!([chatless.clone()]));
        assert!(!exists(&app, &chatless).await);
        assert!(!root.path().join("user_data").join(&chatless).exists());
        let store = app.store.for_user(&idle).await.unwrap();
        let live: Vec<String> = store
            .session_facts()
            .await
            .unwrap()
            .into_iter()
            .filter(|fact| fact.status.as_deref() != Some("deleted"))
            .map(|fact| fact.id)
            .collect();
        assert_eq!(live, vec![recent.clone()]);
        assert!(!live.contains(&old));
        drop(store);
        assert_eq!(due_at(&app, &idle).await, Some(start + 50 * DAY));
        assert_eq!(due_at(&app, &active).await, Some(start + 55 * DAY));
        assert_eq!(due_at(&app, &upgraded).await, None);
        assert_eq!(due_at(&app, &tester).await, None);
        assert!(exists(&app, &upgraded).await && exists(&app, &tester).await);

        // Day 50: the idle guest's last chat goes, and the guest with it (sign-in included).
        let report = run(&app, start + 50 * DAY, false, false).await.unwrap();
        assert_eq!(report["accounts"], json!([idle.clone()]));
        assert_eq!(report["sign_ins"], 1);
        assert!(!exists(&app, &idle).await);
        assert_eq!(due_at(&app, &idle).await, None);
        assert!(exists(&app, &active).await);
        assert!(app.store.for_user(&idle).await.is_err());
    }

    #[tokio::test]
    async fn the_pass_waits_while_the_app_is_not_ready() {
        let (_root, app) = crate::runtime_tests::fixture().await;
        app.store.set_registration_policy("open").unwrap();
        let (guest, _) = new_guest(&app).await;
        app.ready.store(false, Ordering::Release);
        pass(&app, now() + 400 * DAY).await.unwrap();
        assert!(exists(&app, &guest).await);
    }

    #[tokio::test]
    async fn retention_follows_the_agent_owner_and_the_app_default() {
        use crate::phase3_api::plus_tier_tests::{member, owned_agent};
        let (_root, app) = crate::runtime_tests::fixture().await;
        let days = |agent: String| {
            let app = app.clone();
            async move {
                crate::api::embed::guest_retention_days(&app, &agent)
                    .await
                    .unwrap()
            }
        };
        // An administrator's agent, and an agent that is gone, take the app default.
        assert_eq!(days("shared_default".into()).await, 30);
        assert_eq!(days("no_such_agent".into()).await, 30);
        // A Plus owner's agent keeps its guests' chats for the plan's days.
        app.store
            .save_entitlement_tier(
                access::Tier {
                    id: "plus".into(),
                    revision: 0,
                    model_policy: None,
                    max_sessions: 100,
                    max_active_runs: 25,
                    daily_turns: None,
                    owner_limits: access::OwnerLimits {
                        guest_retention_days: Some(365),
                        ..Default::default()
                    },
                },
                0,
            )
            .await
            .unwrap();
        let owner = member(&app, "retention-owner", "plus").await;
        let agent = owned_agent(&app, &owner).await;
        assert_eq!(days(agent).await, 365);
    }
}
