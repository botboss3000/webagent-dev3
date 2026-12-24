//! The guest archive (`docs/guest-accounts.md`, "Guest archive"). Before the guest retention pass
//! deletes an expired guest chat, [`archive_chat`] copies it into the guest archive of the chat's
//! agent's owner. The owner lists, opens, downloads and deletes their archives through [`router`],
//! which reads only the caller's own store, and [`clean_up`] deletes archives past
//! `request_limits.guest_archive_days`. Rules: `webagent_accounts::guest_archive`; files:
//! `webagent_storage_host::guest_archives`.
use crate::*;
use axum::Extension;
use sqlx::Row;
use webagent_accounts::guest_archive as rules;

/// What happened to one expired chat, for the retention pass's audit event.
pub type Outcome = &'static str;
/// The chat was copied into its owner's archive (or a retry found its copy).
pub const ARCHIVED: Outcome = "archived";
/// Archive files without a row are removed once they are this old (seconds).
const ORPHAN_AGE: u64 = 86_400;
/// Owners one clean-up pass visits, and the delay before a failed visit is tried again.
const BATCH: usize = 25;
const RETRY: u64 = 3_600;
/// Messages one Open request returns.
const PAGE: usize = 50;

/// When guests started being told that expired chats are archived: the first pass of the
/// release that shows the notice. Guests created before it are never archived.
pub async fn since(app: &App, now: u64) -> Result<u64> {
    let pool = &app.store.app_pool;
    sqlx::raw_sql("CREATE TABLE IF NOT EXISTS guest_archive_since(singleton INTEGER PRIMARY KEY CHECK(singleton=1),since INTEGER NOT NULL)")
        .execute(pool)
        .await?;
    sqlx::query("INSERT OR IGNORE INTO guest_archive_since(singleton,since) VALUES(1,?)")
        .bind(i64::try_from(now).unwrap_or(i64::MAX))
        .execute(pool)
        .await?;
    let since: i64 = sqlx::query_scalar("SELECT since FROM guest_archive_since")
        .fetch_one(pool)
        .await?;
    Ok(u64::try_from(since).unwrap_or(u64::MAX))
}

/// What a visitor of `agent` is told before chatting as a guest (the app's signed-out chat and
/// the website widget): days the chats are kept after last use, and the archive's days (0: none).
pub async fn guest_notice(app: &App, agent: &str) -> Result<Value> {
    Ok(
        json!({"keep_days":crate::guest_rules::guest_retention_days(app, agent).await?,
        "archive_days":crate::request_limits::limits(app).guest_archive_days}),
    )
}

/// Copy one expired chat of `guest` (whose store is `chats`) into the guest archive of the
/// chat's agent's owner, before the retention pass deletes the chat. Returns what happened; an
/// error keeps the chat, and the pass tries the guest again later.
pub async fn archive_chat(
    app: &App,
    chats: &Store,
    guest: &str,
    guest_created_at: u64,
    sid: &str,
    now: u64,
) -> Result<Outcome> {
    let limits = crate::request_limits::limits(app);
    if !rules::archives(
        guest_created_at,
        Some(since(app, now).await?),
        limits.guest_archive_days,
    ) {
        return Ok("not archived: guest from before archiving, or archiving off");
    }
    let Some(session) = chats.get(&format!("session:{sid}")).await? else {
        return Ok("not archived: chat gone");
    };
    // A chat without `agent_id` predates per-agent chats and belongs to the default agent, as
    // everywhere else in the app (the Sessions list, runs, usage).
    let agent = session["agent_id"]
        .as_str()
        .unwrap_or("shared_default")
        .to_owned();
    let owner: Option<String> =
        sqlx::query_scalar("SELECT owner_id FROM agent_directory WHERE id=?")
            .bind(&agent)
            .fetch_optional(&app.store.app_pool)
            .await?;
    let Some(owner) = owner else {
        return Ok("not archived: agent gone");
    };
    let Some(account) = app.store.account_by_id(&owner).await? else {
        return Ok("not archived: owner gone");
    };
    let store = app.store.for_user(&owner).await?;
    let id = rules::archive_id(guest, sid);
    if store.has_guest_archive(&id).await? {
        return Ok(ARCHIVED);
    }
    let tier = access::Principal::from_account(&account)?.tier_id;
    let limit = webagent_files::storage_policy::StoragePolicy::live()?.user_limit(&tier);
    let space = rules::space(limit, limits.guest_archive_percent);
    let used = archive_bytes(&store).await?;
    if space.is_some_and(|space| used >= space) {
        return skipped(&store, now).await;
    }
    let rows = sqlx::query(
        "SELECT run_id,role,content,created_at FROM chat WHERE session_id=? ORDER BY seq",
    )
    .bind(sid)
    .fetch_all(&chats.pool)
    .await?;
    let mut messages = Vec::with_capacity(rows.len());
    for row in &rows {
        let role: String = row.get("role");
        if !rules::KEPT_ROLES.contains(&role.as_str()) {
            continue;
        }
        let run: String = row.get("run_id");
        let files = if role == "user" && !run.is_empty() {
            chats
                .get(&format!("message_attachments:{run}"))
                .await?
                .unwrap_or(Value::Null)
        } else {
            Value::Null
        };
        let content = chats.unseal(&row.get::<Vec<u8>, _>("content"))?;
        messages.extend(rules::message(
            &role,
            &content,
            row.get("created_at"),
            &files,
        ));
    }
    let count = messages.len();
    let (first_at, last_at) = (
        messages
            .first()
            .map_or(Value::Null, |item| item["at"].clone()),
        messages
            .last()
            .map_or(Value::Null, |item| item["at"].clone()),
    );
    let chat = json!({"agent_id":agent,"agent_name":agent_name(app, &agent).await,
        "title":session["title"],"created_at":session["created_at"]});
    let (document, omitted) = rules::document(&chat, guest, now, messages);
    // The owner's clean-up visit comes within a day, so a file left by a crash before its row
    // is swept even when no retry archives the chat again.
    webagent_engine::due::earlier(
        &app.store.app_pool,
        &owner,
        rules::GUEST_ARCHIVE_DUE,
        now.saturating_add(ORPHAN_AGE),
    )
    .await?;
    let bytes = store.write_guest_archive(&id, &document).await?;
    if space.is_some_and(|space| used.saturating_add(bytes) > space) {
        store.remove_guest_archive(&id).await?;
        return skipped(&store, now).await;
    }
    let summary = store.encode_user_record(&json!({"title":session["title"],
        "first_at":first_at,"last_at":last_at,"omitted":omitted}))?;
    sqlx::query("INSERT INTO guest_archives(id,agent_id,guest,summary,messages,archived_at,delete_after,bytes) VALUES(?,?,?,?,?,?,?,?) ON CONFLICT(id) DO NOTHING")
        .bind(&id)
        .bind(&agent)
        .bind(rules::guest_label(guest))
        .bind(summary)
        .bind(i64::try_from(count.saturating_sub(omitted)).unwrap_or(i64::MAX))
        .bind(i64::try_from(now).unwrap_or(i64::MAX))
        .bind(i64::try_from(rules::delete_after(now, limits.guest_archive_days)).unwrap_or(i64::MAX))
        .bind(i64::try_from(bytes).unwrap_or(i64::MAX))
        .execute(&store.pool)
        .await?;
    Ok(ARCHIVED)
}

/// The agent's name at archive time (empty when it cannot be read).
async fn agent_name(app: &App, agent: &str) -> String {
    let Ok(scoped) = webagent_app_state::admin_agent_view(app, agent).await else {
        return String::new();
    };
    sqlx::query_scalar::<_, String>("SELECT name FROM agents WHERE id=?")
        .bind(agent)
        .fetch_optional(&scoped.store.agent_pool)
        .await
        .ok()
        .flatten()
        .unwrap_or_default()
}

/// Bytes of an account's archive files.
async fn archive_bytes(store: &Store) -> Result<u64> {
    let bytes: i64 = sqlx::query_scalar("SELECT COALESCE(SUM(bytes),0) FROM guest_archives")
        .fetch_one(&store.pool)
        .await?;
    Ok(u64::try_from(bytes).unwrap_or(0))
}

/// The owner's archive space is full: the chat goes without a copy, and the owner's page says
/// how many went since when.
async fn skipped(store: &Store, now: u64) -> Result<Outcome> {
    sqlx::query("INSERT INTO guest_archive_skipped(singleton,chats,since) VALUES(1,1,?) ON CONFLICT(singleton) DO UPDATE SET chats=chats+1")
        .bind(i64::try_from(now).unwrap_or(i64::MAX))
        .execute(&store.pool)
        .await?;
    Ok("not archived: archive space full")
}

/// Delete the archives past their time for the owners whose clean-up is due (at most
/// [`BATCH`] a pass), with files left without a row; a failed owner is tried again later.
pub async fn clean_up(app: &App, now: u64) -> Result<()> {
    let pool = &app.store.app_pool;
    let mut due = webagent_engine::due::passed(pool, rules::GUEST_ARCHIVE_DUE, now).await?;
    due.truncate(BATCH);
    for owner in &due {
        if let Err(error) = visit(app, owner, now).await {
            tracing::warn!(%error, "Guest archive clean-up failed; trying again later");
            webagent_engine::due::set(
                pool,
                owner,
                rules::GUEST_ARCHIVE_DUE,
                Some(now.saturating_add(RETRY)),
            )
            .await?;
        }
    }
    Ok(())
}

async fn visit(app: &App, owner: &str, now: u64) -> Result<()> {
    let pool = &app.store.app_pool;
    if app.store.account_by_id(owner).await?.is_none() {
        return webagent_engine::due::set(pool, owner, rules::GUEST_ARCHIVE_DUE, None).await;
    }
    let store = app.store.for_user(owner).await?;
    let expired: Vec<String> =
        sqlx::query_scalar("SELECT id FROM guest_archives WHERE delete_after<=?")
            .bind(i64::try_from(now).unwrap_or(i64::MAX))
            .fetch_all(&store.pool)
            .await?;
    for id in &expired {
        store.remove_guest_archive(id).await?;
    }
    let orphans = store.sweep_guest_archive_files(ORPHAN_AGE).await?;
    if !expired.is_empty() || orphans > 0 {
        app.store
            .accounts_repository()
            .audit_guest_retention(
                "guest_archives_expired",
                &json!({"user_id":owner,"archives":expired.len(),"orphan_files":orphans}),
            )
            .await?;
    }
    let next: Option<i64> = sqlx::query_scalar("SELECT MIN(delete_after) FROM guest_archives")
        .fetch_one(&store.pool)
        .await?;
    webagent_engine::due::set(
        pool,
        owner,
        rules::GUEST_ARCHIVE_DUE,
        next.map(|at| u64::try_from(at).unwrap_or(0)),
    )
    .await
}

/// The signed-in account whose archives a request reads: never a guest or a restricted credential.
fn caller(identity: &Value) -> Result<String, ApiError> {
    let forbidden = || {
        ApiError(
            StatusCode::FORBIDDEN,
            "Sign in to see your guest archive".into(),
        )
    };
    if access::identity::CredentialKind::restricted_document(identity)
        || identity["_role"] == "guest"
    {
        return Err(forbidden());
    }
    identity["_user_id"]
        .as_str()
        .filter(|user| !user.is_empty())
        .map(str::to_owned)
        .ok_or_else(forbidden)
}

/// The caller's own store: archives are only ever read from the account that owns them.
async fn own_store(app: &App, identity: &Value) -> Result<Store, ApiError> {
    Ok(app.store.for_user(&caller(identity)?).await?)
}

fn not_found() -> ApiError {
    ApiError(StatusCode::NOT_FOUND, "Archive not found".into())
}

#[derive(Deserialize)]
struct ListQuery {
    agent_id: String,
}

/// The caller's archives of one agent's guests, newest first, with the archive space.
async fn list(
    Extension(app): Extension<App>,
    Extension(identity): Extension<Value>,
    Query(query): Query<ListQuery>,
) -> Api {
    let user = caller(&identity)?;
    let store = own_store(&app, &identity).await?;
    let rows = sqlx::query("SELECT id,guest,summary,messages,archived_at,delete_after,bytes FROM guest_archives WHERE agent_id=? ORDER BY archived_at DESC LIMIT 1000")
        .bind(&query.agent_id)
        .fetch_all(&store.pool)
        .await
        .map_err(anyhow::Error::from)?;
    let mut archives = Vec::with_capacity(rows.len());
    for row in &rows {
        let summary = store.unseal(&row.get::<Vec<u8>, _>("summary"))?;
        archives.push(json!({"id":row.get::<String,_>("id"),"guest":row.get::<String,_>("guest"),
            "title":summary["title"],"first_at":summary["first_at"],"last_at":summary["last_at"],
            "omitted":summary["omitted"],"messages":row.get::<i64,_>("messages"),
            "archived_at":row.get::<i64,_>("archived_at"),"delete_after":row.get::<i64,_>("delete_after"),
            "bytes":row.get::<i64,_>("bytes")}));
    }
    let skipped = sqlx::query("SELECT chats,since FROM guest_archive_skipped")
        .fetch_optional(&store.pool)
        .await
        .map_err(anyhow::Error::from)?
        .map(|row| json!({"chats":row.get::<i64,_>("chats"),"since":row.get::<i64,_>("since")}));
    let limits = crate::request_limits::limits(&app);
    let tier = match app.store.account_by_id(&user).await? {
        Some(account) => Some(access::Principal::from_account(&account)?.tier_id),
        None => None,
    };
    let limit = match tier {
        Some(tier) => webagent_files::storage_policy::StoragePolicy::live()?.user_limit(&tier),
        None => None,
    };
    Ok(Json(
        json!({"archives":archives,"used_bytes":archive_bytes(&store).await?,
        "space_bytes":rules::space(limit, limits.guest_archive_percent),
        "keep_days":limits.guest_archive_days,"skipped":skipped}),
    ))
}

#[derive(Deserialize)]
struct OpenQuery {
    #[serde(default)]
    offset: usize,
}

/// One page of an archive's messages, as data: the page shows them as plain text.
async fn open(
    Extension(app): Extension<App>,
    Extension(identity): Extension<Value>,
    Path(id): Path<String>,
    Query(query): Query<OpenQuery>,
) -> Api {
    let store = own_store(&app, &identity).await?;
    let mut document = store.read_guest_archive(&id).await?.ok_or_else(not_found)?;
    let messages = document["messages"].as_array().cloned().unwrap_or_default();
    let page: Vec<Value> = messages
        .iter()
        .skip(query.offset)
        .take(PAGE)
        .cloned()
        .collect();
    document["total"] = json!(messages.len());
    document["offset"] = json!(query.offset);
    document["messages"] = json!(page);
    Ok(Json(document))
}

/// The archive as a Markdown file: always a download, never shown by the browser.
async fn download(
    Extension(app): Extension<App>,
    Extension(identity): Extension<Value>,
    Path(id): Path<String>,
) -> Result<Response, ApiError> {
    let store = own_store(&app, &identity).await?;
    let document = store.read_guest_archive(&id).await?.ok_or_else(not_found)?;
    let name = format!("attachment; filename=\"guest-chat-{}.md\"", &id[..12]);
    Ok((
        [
            (
                axum::http::header::CONTENT_TYPE,
                "text/markdown; charset=utf-8".to_owned(),
            ),
            (axum::http::header::CONTENT_DISPOSITION, name),
            (
                axum::http::header::X_CONTENT_TYPE_OPTIONS,
                "nosniff".to_owned(),
            ),
            (axum::http::header::CACHE_CONTROL, "no-store".to_owned()),
        ],
        rules::markdown(&document),
    )
        .into_response())
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct DeleteBody {
    ids: Vec<String>,
}

/// Delete archives of the caller's (one chat, or all of a guest's), file then row.
async fn delete(
    Extension(app): Extension<App>,
    Extension(identity): Extension<Value>,
    Json(body): Json<DeleteBody>,
) -> Api {
    if body.ids.is_empty() || body.ids.len() > 1000 {
        return Err(bad("Name 1 to 1000 archives"));
    }
    let user = caller(&identity)?;
    let store = own_store(&app, &identity).await?;
    let mut deleted = 0u64;
    for id in &body.ids {
        deleted += u64::from(store.remove_guest_archive(id).await?);
    }
    if deleted > 0 {
        app.store
            .accounts_repository()
            .audit_guest_retention(
                "guest_archive_deleted",
                &json!({"user_id":user,"archives":deleted}),
            )
            .await?;
    }
    Ok(Json(json!({"deleted":deleted})))
}

/// The owner's archive routes, merged into the signed-in API by the root.
pub fn router() -> Router<App> {
    Router::new()
        .route("/guest-archives", get(list))
        .route("/guest-archives/delete", post(delete))
        .route("/guest-archives/{id}", get(open))
        .route("/guest-archives/{id}/download", get(download))
}
