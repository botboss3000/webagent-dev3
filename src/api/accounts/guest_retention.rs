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
use webagent_accounts::groups::{self, AccountsId, Due};
use webagent_accounts::guest_retention::{self as rules, GuestChat, GUEST_EXPIRY_DUE};
use webagent_accounts_host::group_accounts::GroupAccounts;
use webagent_chat_host_storage::SharedChatStore;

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
    webagent_app_state::guest_created(&app.store.app_pool, user, now).await
}

/// Gives every guest without a visit one now: guests from before this pass existed, and any
/// whose creation's row was lost. Candidates come from plain columns (a guest's username is
/// its id); each visit re-checks the record before changing anything, so a guest that is
/// deleted or upgraded between the two statements only gets a visit that drops its row. Guests
/// of a client group get theirs in the clean-up of that group.
async fn backfill(app: &App, accounts: &GroupAccounts<'_>, now: u64) -> anyhow::Result<u64> {
    let guests = accounts.repository().guest_ids().await?;
    Ok(sqlx::query(
        "INSERT OR IGNORE INTO account_due(user_id,kind,next_due_at) SELECT value,?,? \
         FROM json_each(?)",
    )
    .bind(GUEST_EXPIRY_DUE)
    .bind(i64::try_from(now).unwrap_or(i64::MAX))
    .bind(serde_json::to_string(&guests)?)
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
    /// The groups `accounts` were in, whose sign-in records go at the end.
    gone: HashMap<String, HashSet<String>>,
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
        match backfill(app, &GroupAccounts::App(&app.store), now).await {
            Ok(added) if added > 0 => tracing::info!(added, "Guest expiry visits added"),
            Ok(_) => {}
            Err(error) => {
                BACKFILLED.store(false, Ordering::Release);
                return Err(error);
            }
        }
    }
    // Guests created from the first pass of this release on were told about the archive.
    webagent_app_access::guest_archive::since(app, now).await?;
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
    run(app, now, dry_run, true).await?;
    if !dry_run {
        webagent_app_access::guest_archive::clean_up(app, now).await?;
    }
    Ok(())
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
    if let Err(error) = clean_up_groups(app, limits.guest_log_days, now).await {
        tracing::warn!(%error, "Clean-up of client accounts failed");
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

/// The same for the client groups that are due: details of their guests and ended sign-ins. One
/// that fails stays due and does not hold up the others.
async fn clean_up_groups(app: &App, detail_days: u32, now: u64) -> anyhow::Result<()> {
    let pool = &app.store.app_pool;
    let at = i64::try_from(now).unwrap_or(i64::MAX);
    for due in groups::take_due(pool, Due::CleanUp, at).await? {
        let cleaned = async {
            let accounts = GroupAccounts::open(&app.store, due.group.clone()).await?;
            backfill(app, &accounts, now).await?;
            accounts
                .repository()
                .clean_up_group(detail_days, now)
                .await?;
            // Every day, also when nothing is left: a sign-in made meanwhile asks for tomorrow
            // too, which taking the group off the list would lose.
            due.again(pool, at.saturating_add(DAY as i64)).await
        };
        if let Err(error) = cleaned.await {
            tracing::warn!(%error, group = due.group.as_str(), "Clean-up of a client's accounts failed; tried again");
        }
    }
    Ok(())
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
    // Every group gets its turn before a failure is returned.
    let (mut sign_ins, mut failed) = (0, None);
    for (group, guests) in &report.gone {
        let deleted = async {
            let accounts = GroupAccounts::open(&app.store, AccountsId::parse(group)?).await?;
            accounts.repository().delete_sign_ins(guests).await
        };
        match deleted.await {
            Ok(deleted) => sign_ins += deleted,
            Err(error) => failed = Some(error),
        }
    }
    if let Some(error) = failed {
        return Err(error);
    }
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

/// One guest's chats: session id and its retention, newest message or direct call (or creation)
/// first used.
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
    // A direct call of an outside agent writes no message.
    let last: HashMap<String, i64> = sqlx::query_as(
        "SELECT session_id,MAX(at) FROM (SELECT session_id,MAX(created_at) AS at FROM chat \
         GROUP BY session_id UNION ALL SELECT session_id,MAX(created_at) FROM outside_calls \
         GROUP BY session_id) GROUP BY session_id",
    )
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

/// When to look again at a guest who is in somebody else's chat: that chat's agent keeps the guest
/// as long as one of their own chats, counted from when they joined or the chat's last activity.
/// `None`: no such chat keeps them. The chat itself is its owner's and is never touched here.
async fn joined_until(app: &App, guest: &str, now: u64) -> anyhow::Result<Option<u64>> {
    let mut until: Option<u64> = None;
    for (sid, owner, agent, joined_at) in app.store.shared_joined_by(guest).await? {
        if !app.store.account_exists(&owner).await? {
            continue;
        }
        let session = app
            .store
            .for_user(&owner)
            .await?
            .get(&format!("session:{sid}"))
            .await?;
        let Some(session) = session.filter(|session| session["status"] != "deleted") else {
            continue;
        };
        let used = session["last_active_at"].as_i64().unwrap_or(0);
        let chat = GuestChat {
            last_used: u64::try_from(used.max(joined_at)).unwrap_or(0),
            retention_days: crate::api::embed::guest_retention_days(app, &agent).await?,
        };
        let expires = chat.expires_at();
        if expires > now {
            until = Some(until.map_or(expires, |known| known.min(expires)));
        }
    }
    Ok(until)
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
    // A group that cannot be opened fails the visit: its guest is not taken for gone.
    let accounts = GroupAccounts::of_user(&app.store, guest).await?;
    let repo = accounts.repository();
    let Some(created_at) = repo.guest_created_at(guest, now).await? else {
        if !dry_run {
            webagent_engine::due::set(pool, guest, GUEST_EXPIRY_DUE, None).await?;
        }
        return Ok(());
    };
    let store = app.store.for_user(guest).await?;
    let chats = chats(app, &store).await?;
    let mut plan = rules::visit(
        &chats.iter().map(|(_, chat)| *chat).collect::<Vec<_>>(),
        created_at,
        limits.default_guest_retention_days,
        now,
    );
    if plan.delete_account {
        // An outside agent may still come back as this guest.
        let kept = webagent_outside_agents_host::kept_until(&app.store, guest, now).await?;
        if kept.is_some() {
            plan.delete_account = false;
            plan.next_due = kept;
        }
    }
    if plan.delete_account {
        if let Some(until) = joined_until(app, guest, now).await? {
            plan.delete_account = false;
            plan.next_due = Some(until);
        }
    }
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
    let mut archive: HashMap<&'static str, usize> = HashMap::new();
    for at in &plan.expired {
        let sid = &chats[*at].0;
        // Copied into the owner's guest archive first; an error keeps the chat for a retry.
        let outcome = webagent_app_access::guest_archive::archive_chat(
            app,
            &scoped.store,
            guest,
            created_at,
            sid,
            now,
        )
        .await?;
        *archive.entry(outcome).or_default() += 1;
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
            &json!({"user_id":guest,"chats":deleted.len(),"session_ids":deleted,
                "archive":archive}),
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
    webagent_outside_agents_host::forget_guest(&app.store, guest, now).await?;
    app.store.shared_forget_person(guest).await?;
    webagent_app_messages::forget_person(&app.store.app_pool, guest).await?;
    let details = json!({"chats":deleted.len(),"session_ids":deleted,
        "memberships":memberships,"widget_tokens":widget_tokens});
    if repo.delete_guest(guest, &details).await? == webagent_accounts::GuestDeletion::Deleted {
        report.accounts.push(guest.to_owned());
        report
            .gone
            .entry(accounts.id().as_str().to_owned())
            .or_default()
            .insert(guest.to_owned());
        app.store.remove_account_files(guest).await?;
    }
    webagent_engine::balance_wait::remove_account(pool, guest).await?;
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
            .account_doc(&format!("auth:{}", digest(&json!(token))))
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
        app.store.account_exists(user).await.unwrap()
    }

    #[tokio::test]
    async fn guests_expire_after_their_last_chat_and_others_are_never_touched() {
        let (root, app) = crate::runtime_tests::fixture().await;
        app.store.set_registration_policy("open").unwrap();
        let before = now();
        // The cookie lasts the onboarding agent's retention (the app default, 30 days).
        let (idle, cookie) = new_guest(&app).await;
        assert!(cookie.contains("Max-Age=2592000"), "{cookie}");
        // The guest's own creation time: the clock may pass a second meanwhile (#575).
        let start = due_at(&app, &idle).await.unwrap() - DAY;
        assert!((before..=now()).contains(&start));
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
        let own = GroupAccounts::App(&app.store);
        assert_eq!(backfill(&app, &own, start).await.unwrap(), 1);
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

    /// An outside agent that calls the tools itself writes no message, yet uses the chat.
    #[tokio::test]
    async fn a_direct_call_counts_as_use_of_a_guests_chat() {
        let (_root, app) = crate::runtime_tests::fixture().await;
        app.store.set_registration_policy("open").unwrap();
        let (guest, _) = new_guest(&app).await;
        let start = due_at(&app, &guest).await.unwrap() - DAY;
        let sid = chat_used_at(&app, &guest, start).await;
        let store = app.store.for_user(&guest).await.unwrap();
        sqlx::query("INSERT INTO outside_calls VALUES('r1','c1',?,'k','r1',?,NULL)")
            .bind(&sid)
            .bind(i64::try_from(start + 20 * DAY).unwrap())
            .execute(&store.pool)
            .await
            .unwrap();
        drop(store);
        webagent_engine::due::set(&app.store.app_pool, &guest, GUEST_EXPIRY_DUE, Some(start))
            .await
            .unwrap();
        let report = run(&app, start + 31 * DAY, false, false).await.unwrap();
        assert_eq!(report["chats"], 0);
        assert!(exists(&app, &guest).await);
        assert_eq!(due_at(&app, &guest).await, Some(start + 50 * DAY));
        let report = run(&app, start + 50 * DAY, false, false).await.unwrap();
        assert_eq!(report["accounts"], json!([guest.clone()]));
        assert!(!exists(&app, &guest).await);
    }

    /// A guest without a chat of their own stays while the chat they joined is used, and that chat
    /// stays when they go.
    #[tokio::test]
    async fn a_guest_in_somebodys_live_chat_is_kept() {
        let (_root, app) = crate::runtime_tests::fixture().await;
        app.store.set_registration_policy("open").unwrap();
        // The running app has these tables from its start.
        app.store.requester_slots_schema().await.unwrap();
        let (guest, _) = new_guest(&app).await;
        let start = due_at(&app, &guest).await.unwrap() - DAY;
        let sid = crate::runtime_tests::conversation(&app).await;
        app.store
            .register_shared_session("admin", &sid, "shared_default")
            .await
            .unwrap();
        app.store.shared_join(&sid, &guest).await.unwrap();
        let key = format!("session:{sid}");
        let used = start + 20 * DAY;
        let mut session = app.store.get(&key).await.unwrap().unwrap();
        session["last_active_at"] = json!(used);
        app.store.put(&key, &session).await.unwrap();
        webagent_engine::due::set(&app.store.app_pool, &guest, GUEST_EXPIRY_DUE, Some(start))
            .await
            .unwrap();

        let report = run(&app, start + 31 * DAY, false, false).await.unwrap();
        assert_eq!(report["accounts"], json!([]));
        assert!(exists(&app, &guest).await);
        assert_eq!(due_at(&app, &guest).await, Some(used + 30 * DAY));

        let mut connection = app.store.app_pool.acquire().await.unwrap();
        webagent_notifications::help_alerts::put(
            &mut connection,
            "chat",
            "staff",
            "request",
            "shared_default",
            &guest,
            1,
        )
        .await
        .unwrap();
        drop(connection);
        let report = run(&app, used + 30 * DAY, false, false).await.unwrap();
        assert_eq!(report["accounts"], json!([guest.clone()]));
        assert!(!app.store.shared_is_participant(&sid, &guest).await.unwrap());
        let alerts =
            webagent_notifications::help_alerts::for_user(&app.store.app_pool, "staff", 1).await;
        assert!(alerts.unwrap().is_empty());
        assert!(app.store.get(&key).await.unwrap().is_some());
    }

    #[tokio::test]
    async fn an_outside_visitor_stays_while_its_connection_is_open() {
        let (_root, app) = crate::runtime_tests::fixture().await;
        app.store.set_registration_policy("open").unwrap();
        let pool = &app.store.app_pool;
        // The running app has these tables from its start.
        app.store.requester_slots_schema().await.unwrap();
        let guest = app
            .store
            .accounts_repository()
            .create_outside_guest_account(access::initial_guest_access())
            .await
            .unwrap()["user_id"]
            .as_str()
            .unwrap()
            .to_owned();
        let start = now();
        webagent_outside_agents_host::schema(pool).await.unwrap();
        // Opened again on day 10, so it is open until day 40.
        sqlx::query(
            "INSERT INTO outside_connections(id,line_id,user_id,agent_id,way,created_at,\
             expires_at,client_key,visitor_proof,value) \
             VALUES('c','l',?,'shared_default','mcp_agent',?,?,x'00',x'01',x'')",
        )
        .bind(&guest)
        .bind((start + 10 * DAY) as i64)
        .bind((start + 40 * DAY) as i64)
        .execute(pool)
        .await
        .unwrap();
        webagent_engine::due::set(pool, &guest, GUEST_EXPIRY_DUE, Some(start))
            .await
            .unwrap();
        // A guest without a chat would go on day 30.
        let report = run(&app, start + 31 * DAY, true, false).await.unwrap();
        assert_eq!(report["accounts"], json!([]));
        run(&app, start + 31 * DAY, false, false).await.unwrap();
        assert!(exists(&app, &guest).await);
        // A week after the end it goes, and so does its connection.
        let due = due_at(&app, &guest).await;
        assert_eq!(due, Some(start + 47 * DAY));
        let limits = crate::request_limits::limits(&app);
        let mut report = Report::default();
        visit(&app, &guest, &limits, start + 47 * DAY, false, &mut report)
            .await
            .unwrap();
        assert_eq!(report.accounts, [guest.clone()]);
        assert!(!exists(&app, &guest).await);
        let left: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM outside_connections")
            .fetch_one(pool)
            .await
            .unwrap();
        assert_eq!(left, 0);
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
        use crate::plus_tier_moved_tests::{member, owned_agent};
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

    /// A chat of `user` with a guest message, a reply and a notice at `at`, sealed as the app
    /// stores them.
    async fn sealed_chat_at(app: &App, user: &str, at: u64) -> String {
        let mut scoped = app.clone();
        scoped.store = app.store.for_user(user).await.unwrap();
        let sid = crate::runtime_tests::conversation(&scoped).await;
        for (role, text) in [
            ("user", "When are you open?"),
            ("assistant", "From 9 to 5."),
            ("notice", "Run failed: provider error 401"),
        ] {
            sqlx::query(
                "INSERT INTO chat(id,session_id,run_id,role,content,created_at) \
                 VALUES(?,?,'r',?,?,?)",
            )
            .bind(uuid())
            .bind(&sid)
            .bind(role)
            .bind(scoped.store.encode_user_record(&json!(text)).unwrap())
            .bind(i64::try_from(at).unwrap())
            .execute(&scoped.store.pool)
            .await
            .unwrap();
        }
        sid
    }

    /// One signed-in request through the app's router: status, headers and body.
    async fn call(
        app: &App,
        user: &str,
        method: &str,
        uri: &str,
        body: &str,
    ) -> (axum::http::StatusCode, axum::http::HeaderMap, Vec<u8>) {
        use tower::ServiceExt;
        let account = app.store.account_by_id(user).await.unwrap().unwrap();
        let token = crate::runtime_tests::new_cookie();
        app.store
            .put_account_doc(
                &format!("auth:{}", digest(&json!(token))),
                &json!({"user_id":user,"expires":now()+3600,
                    "generation":account["generation"],"csrf":"fixture"}),
            )
            .await
            .unwrap();
        let request = axum::http::Request::builder()
            .method(method)
            .uri(uri)
            .header("cookie", format!("v3_session={token}"))
            .header("x-csrf-token", "fixture")
            .header("content-type", "application/json")
            .body(axum::body::Body::from(body.to_owned()))
            .unwrap();
        let response = crate::router(app.clone()).oneshot(request).await.unwrap();
        let (status, headers) = (response.status(), response.headers().clone());
        let bytes = axum::body::to_bytes(response.into_body(), 1 << 20)
            .await
            .unwrap();
        (status, headers, bytes.to_vec())
    }

    #[tokio::test]
    async fn expired_guest_chats_are_archived_for_the_agent_owner_only() {
        use webagent_accounts::guest_archive as archive;
        let (_root, app) = crate::runtime_tests::fixture().await;
        app.store.set_registration_policy("open").unwrap();
        let start = now();
        // Archiving "began" after both guests were created: their chats are deleted as before.
        webagent_app_access::guest_archive::since(&app, start + 1_000)
            .await
            .unwrap();
        let (before, _) = new_guest(&app).await;
        let (after, _) = new_guest(&app).await;
        let early = sealed_chat_at(&app, &before, start - 10 * DAY).await;
        let late = sealed_chat_at(&app, &after, start).await;
        run(&app, start + 21 * DAY, false, false).await.unwrap();
        let owner = app.store.for_user("admin").await.unwrap();
        assert!(!owner
            .has_guest_archive(&archive::archive_id(&before, &early))
            .await
            .unwrap());
        // From here on guests count as told (the creation time decides, never a chat's time).
        sqlx::query("UPDATE guest_archive_since SET since=0")
            .execute(&app.store.app_pool)
            .await
            .unwrap();
        run(&app, start + 31 * DAY, false, false).await.unwrap();
        let id = archive::archive_id(&after, &late);
        let document = owner.read_guest_archive(&id).await.unwrap().unwrap();
        let texts: Vec<&str> = document["messages"]
            .as_array()
            .unwrap()
            .iter()
            .map(|item| item["text"].as_str().unwrap())
            .collect();
        // Only what the guest and the agent said: the notice is left out.
        assert_eq!(texts, ["When are you open?", "From 9 to 5."]);
        assert_eq!(document["guest"], archive::guest_label(&after));
        // The guest and its chat are gone; the copy is the owner's.
        assert!(!exists(&app, &after).await);
        assert!(webagent_engine::due::all(&app.store.app_pool)
            .await
            .unwrap()
            .iter()
            .any(|(user, kind, _)| user == "admin" && kind == archive::GUEST_ARCHIVE_DUE));
        // The owner lists, opens and downloads it.
        let (status, _, body) = call(
            &app,
            "admin",
            "GET",
            "/api/v3/guest-archives?agent_id=shared_default",
            "",
        )
        .await;
        assert_eq!(status, axum::http::StatusCode::OK);
        let list: Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(list["archives"][0]["id"], id);
        assert_eq!(list["archives"][0]["messages"], 2);
        assert!(list["used_bytes"].as_u64().unwrap() > 0);
        let (status, _, body) = call(
            &app,
            "admin",
            "GET",
            &format!("/api/v3/guest-archives/{id}"),
            "",
        )
        .await;
        assert_eq!(status, axum::http::StatusCode::OK);
        assert_eq!(serde_json::from_slice::<Value>(&body).unwrap()["total"], 2);
        let (status, headers, body) = call(
            &app,
            "admin",
            "GET",
            &format!("/api/v3/guest-archives/{id}/download"),
            "",
        )
        .await;
        assert_eq!(status, axum::http::StatusCode::OK);
        assert_eq!(headers["content-type"], "text/markdown; charset=utf-8");
        assert_eq!(headers["x-content-type-options"], "nosniff");
        assert!(headers["content-disposition"]
            .to_str()
            .unwrap()
            .starts_with("attachment;"));
        assert!(String::from_utf8(body).unwrap().contains("## Guest ("));
        // An id that is not 64 lowercase hex characters names no archive and builds no path.
        for bad in [
            "..%2F..%2Fadmin.db".to_owned(),
            id.to_uppercase(),
            id[..12].to_owned(),
        ] {
            for suffix in ["", "/download"] {
                let uri = format!("/api/v3/guest-archives/{bad}{suffix}");
                let (status, _, _) = call(&app, "admin", "GET", &uri, "").await;
                assert_eq!(status, axum::http::StatusCode::NOT_FOUND, "{uri}");
            }
        }
        // Nobody else reaches it: another account sees none, a guest is refused.
        let other = crate::plus_tier_moved_tests::member(&app, "archive-other", "free").await;
        let (status, _, _) = call(
            &app,
            &other,
            "GET",
            &format!("/api/v3/guest-archives/{id}"),
            "",
        )
        .await;
        assert_eq!(status, axum::http::StatusCode::NOT_FOUND);
        let (_, _, body) = call(
            &app,
            &other,
            "GET",
            "/api/v3/guest-archives?agent_id=shared_default",
            "",
        )
        .await;
        assert_eq!(
            serde_json::from_slice::<Value>(&body).unwrap()["archives"],
            json!([])
        );
        let ids = json!({"ids":[id]}).to_string();
        let (_, _, body) = call(&app, &other, "POST", "/api/v3/guest-archives/delete", &ids).await;
        assert_eq!(
            serde_json::from_slice::<Value>(&body).unwrap()["deleted"],
            0
        );
        assert!(owner.has_guest_archive(&id).await.unwrap());
        let (guest, _) = new_guest(&app).await;
        let (status, _, _) = call(
            &app,
            &guest,
            "GET",
            "/api/v3/guest-archives?agent_id=shared_default",
            "",
        )
        .await;
        assert_eq!(status, axum::http::StatusCode::FORBIDDEN);
        // After its year the clean-up deletes it and the owner's clean-up row goes.
        webagent_app_access::guest_archive::clean_up(&app, start + 31 * DAY + 366 * DAY)
            .await
            .unwrap();
        assert!(owner.read_guest_archive(&id).await.unwrap().is_none());
        assert!(!webagent_engine::due::all(&app.store.app_pool)
            .await
            .unwrap()
            .iter()
            .any(|(user, kind, _)| user == "admin" && kind == archive::GUEST_ARCHIVE_DUE));
    }

    #[tokio::test]
    async fn a_failed_or_partial_archive_keeps_or_repairs_and_a_full_space_deletes_without_a_copy()
    {
        use webagent_accounts::guest_archive as archive;
        use webagent_app_access::guest_archive::{archive_chat, ARCHIVED};
        use webagent_files_host_storage::AttachmentStoreExt;
        let (_root, app) = crate::runtime_tests::fixture().await;
        app.store.set_registration_policy("open").unwrap();
        webagent_app_access::guest_archive::since(&app, 0)
            .await
            .unwrap();
        let start = now();
        let owner = app.store.for_user("admin").await.unwrap();
        let folder = owner
            .root
            .join("user_data")
            .join("admin")
            .join("guest-archives");
        let rows = |id: String| {
            let owner = owner.clone();
            async move {
                sqlx::query_scalar::<_, i64>("SELECT COUNT(*) FROM guest_archives WHERE id=?")
                    .bind(id)
                    .fetch_one(&owner.pool)
                    .await
                    .unwrap()
            }
        };
        // Writing the archive fails (its folder cannot be made): the chat and the guest stay.
        let (first, _) = new_guest(&app).await;
        let first_chat = sealed_chat_at(&app, &first, start).await;
        std::fs::create_dir_all(folder.parent().unwrap()).unwrap();
        std::fs::write(&folder, b"not a folder").unwrap();
        let _ = run(&app, start + 31 * DAY, false, false).await;
        let guest_store = app.store.for_user(&first).await.unwrap();
        assert!(guest_store
            .get(&format!("session:{first_chat}"))
            .await
            .unwrap()
            .is_some());
        let first_id = archive::archive_id(&first, &first_chat);
        assert_eq!(rows(first_id.clone()).await, 0);
        // The retry an hour later archives it, then deletes the chat.
        std::fs::remove_file(&folder).unwrap();
        run(&app, start + 31 * DAY + 2 * 3600, false, false)
            .await
            .unwrap();
        assert_eq!(rows(first_id.clone()).await, 1);
        assert!(!exists(&app, &first).await);
        // The file is sealed: the guest's words are not in it in the clear.
        let sealed = std::fs::read(folder.join(format!("{first_id}.bin"))).unwrap();
        let words = b"When are you open?";
        assert!(!sealed.windows(words.len()).any(|window| window == words));
        // A crash between the file and its row: the next try leaves one row and a readable
        // archive; a try that finds the row (the chat was not deleted) writes no second one.
        let (second, _) = new_guest(&app).await;
        let second_chat = sealed_chat_at(&app, &second, start).await;
        let second_store = app.store.for_user(&second).await.unwrap();
        let second_id = archive::archive_id(&second, &second_chat);
        let try_second = || {
            archive_chat(
                &app,
                &second_store,
                &second,
                start,
                &second_chat,
                start + DAY,
            )
        };
        assert_eq!(try_second().await.unwrap(), ARCHIVED);
        sqlx::query("DELETE FROM guest_archives WHERE id=?")
            .bind(&second_id)
            .execute(&owner.pool)
            .await
            .unwrap();
        assert_eq!(try_second().await.unwrap(), ARCHIVED);
        assert_eq!(try_second().await.unwrap(), ARCHIVED);
        assert_eq!(rows(second_id.clone()).await, 1);
        assert!(owner
            .read_guest_archive(&second_id)
            .await
            .unwrap()
            .is_some());
        // The pass then deletes the chat (and the guest) and writes no second archive.
        run(&app, start + 31 * DAY + 4 * 3600, false, false)
            .await
            .unwrap();
        assert!(!exists(&app, &second).await);
        assert_eq!(rows(second_id.clone()).await, 1);
        // Archive bytes count in the owner's storage, and leave it with the archive.
        let total = |owner: Store| async move {
            sqlx::query_scalar::<_, i64>("SELECT COALESCE(SUM(bytes),0) FROM guest_archives")
                .fetch_one(&owner.pool)
                .await
                .unwrap()
        };
        let before = owner.storage_inputs().await.unwrap().guest_archives;
        assert_eq!(i64::try_from(before).unwrap(), total(owner.clone()).await);
        assert!(before > 0);
        let ids = json!({"ids":[second_id]}).to_string();
        let (status, _, body) =
            call(&app, "admin", "POST", "/api/v3/guest-archives/delete", &ids).await;
        assert_eq!(status, axum::http::StatusCode::OK);
        assert_eq!(
            serde_json::from_slice::<Value>(&body).unwrap()["deleted"],
            1
        );
        assert_eq!(rows(second_id.clone()).await, 0);
        assert!(!folder.join(format!("{second_id}.bin")).exists());
        let after = owner.storage_inputs().await.unwrap().guest_archives;
        assert!(after < before);
        assert_eq!(i64::try_from(after).unwrap(), total(owner.clone()).await);
        // A full archive space (10 % of the administrator's 20 GiB): the chat goes without a
        // copy, the page's count rises, and no older archive is dropped to make room.
        let full = "f".repeat(64);
        sqlx::query("INSERT INTO guest_archives(id,agent_id,guest,summary,messages,archived_at,delete_after,bytes) VALUES(?,'shared_default','Guest older',x'00',1,1,?,?)")
            .bind(&full)
            .bind(i64::try_from(start + 365 * DAY).unwrap())
            .bind(3_i64 << 30)
            .execute(&owner.pool)
            .await
            .unwrap();
        let (third, _) = new_guest(&app).await;
        let third_chat = sealed_chat_at(&app, &third, start).await;
        let third_store = app.store.for_user(&third).await.unwrap();
        let outcome = archive_chat(&app, &third_store, &third, start, &third_chat, start + DAY)
            .await
            .unwrap();
        assert_eq!(outcome, "not archived: archive space full");
        let skipped: i64 = sqlx::query_scalar("SELECT chats FROM guest_archive_skipped")
            .fetch_one(&owner.pool)
            .await
            .unwrap();
        assert_eq!(skipped, 1);
        assert_eq!(rows(full).await, 1);
        assert_eq!(rows(archive::archive_id(&third, &third_chat)).await, 0);
    }
}
