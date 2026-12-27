//! Authenticated encrypted uploads; ownership and admission links stay in the user plane.
//! Files rules live in `webagent_files`; this root-bound adapter supplies App/Store, the session
//! gate, the Storage document/event primitives and the media lane used for image descriptions.
use super::*;
use crate::model_selection::ModelSelectionStoreExt;
use crate::store::storage_limits::AttachmentStoreExt;
use crate::store::storage_limits::StorageLimitsStoreExt;
use crate::store::storage_limits::StorageUsageStoreExt;
use crate::store::StoreRootExt;
use webagent_files::uploads::{self as files, Rejected, UploadInput};
pub(crate) use webagent_files::uploads::{metadata, AttachmentLimits};
use webagent_files::{
    agent_quota_key, attachment_key, message_files_key, reply_files_key, QUOTA_KEY,
};
/// Limits come from the session agent's effective chat-preferences.json on every admission; browsers cannot raise them.
pub(crate) async fn limits(app: &App, sid: &str) -> Result<AttachmentLimits, ApiError> {
    let agent = session_agent_id(app, sid)
        .await
        .map_err(|_| ApiError(StatusCode::NOT_FOUND, "Session not found".into()))?;
    limits_for(app, &agent).await
}
pub(crate) async fn limits_for(app: &App, agent: &str) -> Result<AttachmentLimits, ApiError> {
    crate::chat_config::effective_chat(&app.store, &app.chat_preferences_path, agent)
        .await
        .and_then(|config| webagent_chat::configuration::parse_attachment_limits(&config))
        .map_err(|error| ApiError(StatusCode::SERVICE_UNAVAILABLE, error.to_string()))
}
/// The storage owner's account tier; `None` for stores without an account (fixtures).
pub(crate) async fn owner_tier(app: &App) -> Result<Option<String>, ApiError> {
    let Some(account) = app.store.account_by_id(app.store.current_user_id()).await? else {
        return Ok(None);
    };
    Ok(Some(
        crate::access::Principal::from_account(&account)?.tier_id,
    ))
}
pub(crate) fn live_policy() -> Result<webagent_files::storage_policy::StoragePolicy, ApiError> {
    webagent_files::storage_policy::StoragePolicy::live()
        .map_err(|error| ApiError(StatusCode::SERVICE_UNAVAILABLE, error.to_string()))
}
/// The storage limit of the storage owner's account tier; `None` without one.
async fn account_limit(app: &App) -> Result<Option<u64>, ApiError> {
    let Some(tier) = owner_tier(app).await? else {
        return Ok(None);
    };
    Ok(live_policy()?.user_limit(&tier))
}
/// Bytes the signed-in user may still store under their tier limit (unlimited without
/// one), for writers outside the upload routes such as the Sandbox ability.
pub(crate) async fn storage_room(app: &App) -> Result<u64, ApiError> {
    let Some(limit) = account_limit(app).await? else {
        return Ok(u64::MAX);
    };
    Ok(limit.saturating_sub(app.store.storage_used().await?))
}
/// The signed-in user's storage use against their tier limit, for the near-full notice.
pub(crate) async fn storage_status(app: &App) -> Api {
    let policy = live_policy()?;
    let limit = owner_tier(app)
        .await?
        .and_then(|tier| policy.user_limit(&tier));
    let used = app.store.storage_used().await?;
    let near_limit = limit.is_some_and(|limit| {
        u128::from(used) * 100 >= u128::from(limit) * u128::from(policy.warning_percent)
    });
    let full = app.store.storage_full().await?;
    let auto_cleanup = app
        .store
        .get(crate::store::storage_limits::POLICY_KEY)
        .await?
        .map(|saved| saved["actions"].clone());
    Ok(Json(json!({"used_bytes":used,"limit_bytes":limit,
        "warning_percent":policy.warning_percent,"critical_percent":policy.critical_percent,
        "near_limit":near_limit,"full":full,"auto_cleanup":auto_cleanup})))
}
/// Administrator-only: rewrite the caller's own records with current compression, optionally
/// deleting all their attachments first. Body: `{"delete_attachments": bool}`.
pub(crate) async fn compact_storage(app: &App, body: &Value) -> Api {
    let Some(account) = app.store.account_by_id(app.store.current_user_id()).await? else {
        return Err(ApiError(
            StatusCode::FORBIDDEN,
            "Administrators only".into(),
        ));
    };
    if crate::access::Principal::from_account(&account)?.role != crate::access::Role::Administrator
    {
        return Err(ApiError(
            StatusCode::FORBIDDEN,
            "Administrators only".into(),
        ));
    }
    let delete = match body.get("delete_attachments") {
        None => false,
        Some(Value::Bool(flag)) => *flag,
        Some(_) => return Err(bad("delete_attachments must be true or false")),
    };
    let _guard = app.gate.lock().await;
    Ok(Json(app.store.compact_storage(delete).await?))
}
/// Refuse a write that would take the storage owner past their account tier's limit, or past
/// the lower limit the session's agent sets for that tier on files in its sessions.
async fn check_storage(app: &App, agent: &str, added: u64) -> Result<(), ApiError> {
    use webagent_files::storage_policy::{agent_user_limit, check_user};
    let Some(tier) = owner_tier(app).await? else {
        return Ok(());
    };
    let policy = live_policy()?;
    let too_large = |message| ApiError(StatusCode::PAYLOAD_TOO_LARGE, message);
    check_user(
        policy.user_limit(&tier),
        app.store.storage_used().await?,
        added,
    )
    .map_err(too_large)?;
    let chat = crate::chat_config::effective_chat(&app.store, &app.chat_preferences_path, agent)
        .await
        .map_err(|error| ApiError(StatusCode::SERVICE_UNAVAILABLE, error.to_string()))?;
    let Some(limit) = agent_user_limit(&chat, &tier) else {
        return Ok(());
    };
    let used = quota_bytes(app.store.get(&agent_quota_key(agent)).await?.as_ref());
    check_user(Some(limit), used, added)
        .map_err(|message| too_large(format!("{message} for this agent")))
}
fn quota_bytes(quota: Option<&Value>) -> u64 {
    quota.and_then(|q| q["bytes"].as_u64()).unwrap_or(0)
}
/// Session agent, or not found.
async fn agent_of(app: &App, sid: &str) -> Result<String, ApiError> {
    session_agent_id(app, sid)
        .await
        .map_err(|_| ApiError(StatusCode::NOT_FOUND, "Session not found".into()))
}
pub(crate) async fn request_body(
    app: &App,
    sid: &str,
    request: Request,
) -> Result<Value, ApiError> {
    let media = request
        .headers()
        .get("content-type")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .split(';')
        .next()
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase();
    if media != "application/json"
        && !(media.starts_with("application/") && media.ends_with("+json"))
    {
        return Err(ApiError(
            StatusCode::UNSUPPORTED_MEDIA_TYPE,
            "Attachment upload requires JSON".into(),
        ));
    }
    let (limits, storage) = (limits(app, sid).await?, account_limit(app).await?);
    let maximum = files::envelope_limit(limits, storage);
    let too_large = || {
        ApiError(
            StatusCode::PAYLOAD_TOO_LARGE,
            files::too_large_message(limits, storage),
        )
    };
    // A declared size over the limit is refused unread. The declaration is not trusted: what
    // arrives is counted too, and reading stops at the limit.
    let declared = request
        .headers()
        .get("content-length")
        .and_then(|value| value.to_str().ok()?.parse::<u64>().ok());
    if declared.is_some_and(|bytes| bytes > maximum as u64) {
        return Err(too_large());
    }
    let bytes = axum::body::to_bytes(request.into_body(), maximum)
        .await
        .map_err(|_| too_large())?;
    serde_json::from_slice(&bytes).map_err(|_| bad("Invalid attachment JSON"))
}
pub(crate) async fn upload(
    State(app): State<App>,
    Path(sid): Path<String>,
    Json(body): Json<Value>,
) -> Api {
    let owner = crate::shared_chat::actor(&app).to_owned();
    upload_with(app, sid, body, |kind, content| async move {
        tokio::task::spawn_blocking(move || webagent_extract::isolated::run(kind, &content, &owner))
            .await
            .unwrap_or(Err(webagent_extract::Failure::Damaged))
    })
    .await
}
/// The session, a retry of the same upload and storage, checked before the document read
/// (so a retry or an over-limit file never starts a reader) and again under the gate,
/// since another request may have changed them while the reader ran.
/// `Some` is the saved upload's metadata: a retry, answered without saving again.
async fn upload_checks(
    app: &App,
    sid: &str,
    aid: &str,
    fingerprint: &str,
    uploader: &str,
    agent: &str,
    bytes: u64,
) -> Result<Option<Value>, ApiError> {
    let session = app
        .store
        .get(&key("session", sid))
        .await?
        .ok_or_else(|| bad("Session not found"))?;
    if session["status"] != "active" {
        return Err(ApiError(StatusCode::NOT_FOUND, "Session not found".into()));
    }
    if let Some(saved) = app.store.get(&attachment_key(aid)).await? {
        if !files::same_upload(&saved, sid, fingerprint, draft_owner(app, &saved), uploader) {
            return Err(conflict("Upload identifier reused"));
        }
        return Ok(Some(metadata(&saved)));
    }
    check_storage(app, agent, bytes).await?;
    Ok(None)
}
/// `upload` with the document reader passed in, so tests can act while a read runs.
pub(crate) async fn upload_with<R, F>(app: App, sid: String, body: Value, read: R) -> Api
where
    R: FnOnce(webagent_extract::Kind, Vec<u8>) -> F,
    F: std::future::Future<Output = Result<String, webagent_extract::Failure>>,
{
    let agent = agent_of(&app, &sid).await?;
    let limits = limits_for(&app, &agent).await?;
    let uploader = crate::shared_chat::actor(&app).to_owned();
    let aid = required(&body, "client_upload_id", 64)?;
    if !files::upload_id_ok(aid) {
        return Err(bad("Invalid upload identifier"));
    }
    let name = required(&body, "name", 255)?;
    let media = files::normalize_media(required(&body, "media_type", 128)?);
    if !files::name_ok(name) || !files::allowed_media(&media) {
        return Err(bad("Unsupported file name or type"));
    }
    let encoded = required(&body, "data", usize::MAX)?;
    let new = files::new_upload(
        limits,
        UploadInput {
            id: aid,
            session_id: &sid,
            uploader_id: &uploader,
            name,
            media_type: &media,
            data: encoded,
            created_at: now(),
        },
    )
    .map_err(|rejected| match rejected {
        Rejected::Invalid(message) => bad(message),
        Rejected::TooLarge(message) => ApiError(StatusCode::PAYLOAD_TOO_LARGE, message),
    })?;
    let (fingerprint, bytes) = (new.fingerprint.clone(), new.bytes);
    if let Some(saved) =
        upload_checks(&app, &sid, aid, &fingerprint, &uploader, &agent, bytes).await?
    {
        return Ok(Json(saved));
    }
    // Office and PDF text, read once in the isolated reader (docs/attachment-extraction.md),
    // with no gate held: a slow document never holds up other requests. Whatever it
    // returns, the upload is kept and the original stays downloadable.
    let mut read_result = None;
    if let Some(kind) = files::extract_kind(&media).and_then(webagent_extract::Kind::from_arg) {
        read_result = Some(read(kind, new.content.clone()).await);
    }
    // Persist first, then describe on demand at admission. Upload retries never bill a model twice.
    let _guard = app.gate.lock().await;
    if let Some(saved) =
        upload_checks(&app, &sid, aid, &fingerprint, &uploader, &agent, bytes).await?
    {
        return Ok(Json(saved));
    }
    let quota = files::quota_with(app.store.get(QUOTA_KEY).await?.as_ref(), new.bytes)
        .ok_or_else(|| conflict("Attachment byte count exceeds machine accounting range"))?;
    let agent_quota = agent_quota_key(&agent);
    let agent_used = files::quota_with(app.store.get(&agent_quota).await?.as_ref(), new.bytes)
        .ok_or_else(|| conflict("Attachment byte count exceeds machine accounting range"))?;
    let mut new = new;
    new.record["agent_id"] = json!(agent);
    match read_result {
        Some(Ok(text)) => {
            new.record["text"] = json!(text);
            new.record["extracted_by"] = json!("document_reader");
        }
        Some(Err(failure)) => {
            new.record["extraction"] = json!(match failure {
                webagent_extract::Failure::NoText => "no_text",
                webagent_extract::Failure::Encrypted => "encrypted",
                webagent_extract::Failure::TooLarge => "too_large",
                webagent_extract::Failure::Damaged => "damaged",
                webagent_extract::Failure::Busy => "busy",
            })
        }
        None => {}
    }
    let info = metadata(&new.record);
    app.store.write_blob(aid, &media, &new.content).await?;
    app.store
        .atomic_docs_event(
            vec![
                (attachment_key(aid), new.record),
                (QUOTA_KEY.into(), quota),
                (agent_quota, agent_used),
            ],
            &sid,
            "attachment_uploaded",
            &info,
        )
        .await?;
    Ok(Json(info))
}
/// Save a tool-produced file as a sent attachment of `run_id`'s agent reply. Retrying the
/// same identifier returns the saved metadata. The record, quota and reply link commit
/// together; both records carry the session, so deleting the session deletes them.
pub(crate) async fn publish_reply_file(
    app: &App,
    sid: &str,
    run_id: &str,
    aid: &str,
    name: &str,
    media: &str,
    data: &str,
) -> Result<Value, ApiError> {
    let agent = agent_of(app, sid).await?;
    let limits = limits_for(app, &agent).await?;
    let uploader = crate::shared_chat::actor(app).to_owned();
    if !files::upload_id_ok(aid) || !files::name_ok(name) || !files::allowed_media(media) {
        return Err(bad("Unsupported reply file"));
    }
    let mut new = files::new_upload(
        limits,
        UploadInput {
            id: aid,
            session_id: sid,
            uploader_id: &uploader,
            name,
            media_type: media,
            data,
            created_at: now(),
        },
    )
    .map_err(|rejected| match rejected {
        Rejected::Invalid(message) => bad(message),
        Rejected::TooLarge(message) => ApiError(StatusCode::PAYLOAD_TOO_LARGE, message),
    })?;
    // Sent, not a draft: the composer never offers it and it is immutable.
    new.record["run_id"] = json!(run_id);
    new.record["agent_id"] = json!(agent);
    let info = metadata(&new.record);
    let _guard = app.gate.lock().await;
    let link_key = reply_files_key(run_id);
    let mut link = app
        .store
        .get(&link_key)
        .await?
        .unwrap_or_else(|| json!({"session_id":sid,"files":[]}));
    if link["session_id"] != sid {
        return Err(conflict("Reply attachments belong to another session"));
    }
    if let Some(saved) = link["files"]
        .as_array()
        .and_then(|files| files.iter().find(|file| file["id"] == aid))
    {
        return Ok(saved.clone());
    }
    if app.store.get(&attachment_key(aid)).await?.is_some() {
        return Err(conflict("Upload identifier reused"));
    }
    check_storage(app, &agent, new.bytes).await?;
    let quota = files::quota_with(app.store.get(QUOTA_KEY).await?.as_ref(), new.bytes)
        .ok_or_else(|| conflict("Attachment byte count exceeds machine accounting range"))?;
    let agent_quota = agent_quota_key(&agent);
    let agent_used = files::quota_with(app.store.get(&agent_quota).await?.as_ref(), new.bytes)
        .ok_or_else(|| conflict("Attachment byte count exceeds machine accounting range"))?;
    app.store.write_blob(aid, media, &new.content).await?;
    link["files"]
        .as_array_mut()
        .ok_or_else(|| conflict("Invalid reply attachments"))?
        .push(info.clone());
    app.store
        .atomic_docs_event(
            vec![
                (attachment_key(aid), new.record),
                (QUOTA_KEY.into(), quota),
                (agent_quota, agent_used),
                (link_key, link),
            ],
            sid,
            "attachment_uploaded",
            &info,
        )
        .await?;
    Ok(info)
}
pub(crate) async fn upload_delete(
    State(app): State<App>,
    Path((sid, aid)): Path<(String, String)>,
) -> Api {
    let _guard = app.gate.lock().await;
    if let Some(record) = app.store.get(&attachment_key(&aid)).await? {
        if record["session_id"] != sid {
            return Err(ApiError(
                StatusCode::NOT_FOUND,
                "Attachment not found".into(),
            ));
        }
        // Somebody who joined takes back only what they attached themselves.
        if !owns_chat(&app) {
            require_draft_owner(&app, &record)?;
        }
        if !record["run_id"].is_null() {
            return Err(conflict(
                "Sent attachments are preserved with their message",
            ));
        }
    }
    app.store.delete_pending_upload(&sid, &aid).await?;
    Ok(Json(json!({"deleted":true})))
}
pub(crate) async fn lookup(app: &App, sid: &str, aid: &str) -> Result<Value, ApiError> {
    if !files::upload_id_ok(aid) {
        return Err(ApiError(
            StatusCode::NOT_FOUND,
            "Attachment not found".into(),
        ));
    }
    let record = app
        .store
        .get(&attachment_key(aid))
        .await?
        .filter(|v| v["session_id"] == sid)
        .ok_or_else(|| ApiError(StatusCode::NOT_FOUND, "Attachment not found".into()))?;
    require_seen_file(app, sid, &record).await?;
    Ok(record)
}
/// Refuses a sent file outside the reader's part of the chat, as one that does not exist: a file
/// counts by its run, or by the reply it was sent with. An unsent file is its uploader's.
async fn require_seen_file(app: &App, sid: &str, record: &Value) -> Result<(), ApiError> {
    let Some(run) = record["run_id"].as_str() else {
        return Ok(());
    };
    if crate::shared_chat::sees_run(app, run).await? {
        return Ok(());
    }
    let replied = app
        .store
        .get(&reply_files_key(run))
        .await?
        .is_some_and(|link| {
            link["files"]
                .as_array()
                .is_some_and(|files| files.iter().any(|file| file["id"] == record["id"]))
        });
    let earliest = crate::shared_chat::earliest(app);
    let reply = format!("assistant:{run}");
    if replied
        && app
            .store
            .chat_has_message_from(sid, &reply, earliest)
            .await?
    {
        return Ok(());
    }
    Err(ApiError(
        StatusCode::NOT_FOUND,
        "Attachment not found".into(),
    ))
}
/// The conversation-tree root of a session: itself when it has no spawn record.
async fn tree_root(app: &App, sid: &str) -> String {
    app.store
        .get(&format!("core_spawn_origin:{sid}"))
        .await
        .ok()
        .flatten()
        .and_then(|origin| origin["root_session_id"].as_str().map(str::to_owned))
        .unwrap_or_else(|| sid.to_owned())
}

/// The upload record `id` in session `sid`, or one belonging to another session of the same
/// conversation tree. A parent may inspect what its sub-agents produced; anything outside
/// the tree is reported as not found, exactly as an unknown id would be.
pub(crate) async fn lookup_in_tree(app: &App, sid: &str, aid: &str) -> Result<Value, ApiError> {
    if !files::upload_id_ok(aid) {
        return Err(ApiError(
            StatusCode::NOT_FOUND,
            "Attachment not found".into(),
        ));
    }
    let record = app
        .store
        .get(&attachment_key(aid))
        .await?
        .ok_or_else(|| ApiError(StatusCode::NOT_FOUND, "Attachment not found".into()))?;
    if record["session_id"] == sid {
        return Ok(record);
    }
    let owner = record["session_id"].as_str().unwrap_or("");
    if owner.is_empty() || tree_root(app, owner).await != tree_root(app, sid).await {
        return Err(ApiError(
            StatusCode::NOT_FOUND,
            "Attachment not found".into(),
        ));
    }
    Ok(record)
}

/// A text upload's record with its file text filled in, in memory only.
async fn with_file_text(app: &App, mut record: Value) -> Result<Value, ApiError> {
    if record["schema_version"] == 3
        && files::textual_media(record["media_type"].as_str().unwrap_or(""))
    {
        let bytes = app
            .store
            .attachment_bytes(&record)
            .await
            .map_err(|_| bad("Attachment bytes unavailable"))?;
        if let Some(text) = files::file_text(&record, &bytes) {
            record["text"] = json!(text);
        }
    }
    Ok(record)
}
fn draft_owner<'a>(app: &'a App, record: &'a Value) -> &'a str {
    files::draft_owner(record, app.store.current_user_id())
}
/// Whether the caller is the owner of the chat they are in.
fn owns_chat(app: &App) -> bool {
    app.chat_access
        .as_ref()
        .is_none_or(|access| access.is_owner())
}
fn require_draft_owner(app: &App, record: &Value) -> Result<(), ApiError> {
    if draft_owner(app, record) != crate::shared_chat::actor(app) {
        return Err(ApiError(
            StatusCode::NOT_FOUND,
            "Attachment not found".into(),
        ));
    }
    Ok(())
}
// Only the owning session can read this encrypted attachment record. The
// model-facing copy was already saved with the message at admission.
pub(crate) async fn attachment_get(
    State(app): State<App>,
    Path((sid, aid)): Path<(String, String)>,
) -> Api {
    if !files::upload_id_ok(&aid) {
        return Err(ApiError(
            StatusCode::NOT_FOUND,
            "Attachment not found".into(),
        ));
    }
    let record = app
        .store
        .get(&attachment_key(&aid))
        .await?
        .ok_or_else(|| ApiError(StatusCode::NOT_FOUND, "Attachment not found".into()))?;
    require_seen_file(&app, &sid, &record).await?;
    let record = with_file_text(&app, record).await?;
    files::sent_view(&record, &sid)
        .map(Json)
        .ok_or_else(|| ApiError(StatusCode::NOT_FOUND, "Attachment not found".into()))
}
pub(crate) async fn upload_content(
    State(app): State<App>,
    Path((sid, aid)): Path<(String, String)>,
) -> Result<Response, ApiError> {
    let record = lookup(&app, &sid, &aid).await?;
    if record["run_id"].is_null() {
        require_draft_owner(&app, &record)?;
    }
    let bytes = app
        .store
        .attachment_bytes(&record)
        .await
        .map_err(|_| bad("Attachment bytes unavailable"))?;
    let media = record["media_type"]
        .as_str()
        .unwrap_or("application/octet-stream");
    let mut response = bytes.into_response();
    response.headers_mut().insert(
        "content-type",
        HeaderValue::from_str(files::served_media(media)).map_err(|_| bad("Invalid media type"))?,
    );
    response.headers_mut().insert(
        "content-disposition",
        HeaderValue::from_static(if files::inline_media(media) {
            "inline"
        } else {
            "attachment"
        }),
    );
    response.headers_mut().insert(
        "content-security-policy",
        HeaderValue::from_static(files::CONTENT_SECURITY_POLICY),
    );
    Ok(response)
}
pub(crate) async fn prepare_uploads(
    app: &App,
    sid: &str,
    agent: &str,
    rid: &str,
    value: Option<&Value>,
    prepared: &mut attachments::Prepared,
) -> Result<(), ApiError> {
    if value.is_none() && prepared.metadata.is_empty() {
        return Ok(());
    }
    // The session may still be pending admission, so its agent is supplied by the caller.
    let limits = limits_for(app, agent).await?;
    let empty = json!([]);
    let ids = value
        .unwrap_or(&empty)
        .as_array()
        .ok_or_else(|| bad("Attachment IDs must be an array"))?;
    files::check_message_limits(limits, ids.len(), prepared).map_err(|message| bad(&message))?;
    let mut seen = std::collections::HashSet::new();
    for id in ids {
        let id = id
            .as_str()
            .filter(|id| seen.insert(*id))
            .ok_or_else(|| bad("Invalid or duplicate attachment identifier"))?;
        let record = lookup(app, sid, id).await?;
        files::check_record_size(limits, &record).map_err(|message| bad(&message))?;
        if !record["run_id"].is_null() {
            return Err(conflict("Attachment is already sent"));
        }
        require_draft_owner(app, &record)?;
        let record = with_file_text(app, record).await?;
        prepared.claim_upload(id, record, rid);
    }
    Ok(())
}
pub(crate) async fn message_files(app: &App, messages: &mut [Value]) -> Result<()> {
    for message in messages.iter_mut() {
        let Some(rid) = message["run_id"].as_str().map(str::to_owned) else {
            continue;
        };
        if message["role"] == "user" {
            if let Some(files) = app.store.get(&message_files_key(&rid)).await? {
                message["attachments"] = files;
            }
        // Only the run's final reply shows its files, not its progress notes.
        } else if message["role"] == "assistant" && message["id"] == format!("assistant:{rid}") {
            if let Some(link) = app.store.get(&reply_files_key(&rid)).await? {
                message["attachments"] = link["files"].clone();
            }
        }
    }
    Ok(())
}

pub(crate) async fn upload_describe(
    State(app): State<App>,
    Path((sid, aid)): Path<(String, String)>,
) -> Api {
    let record = lookup(&app, &sid, &aid).await?;
    // A description is a model call outside anybody's own limits, so only the chat's owner gets
    // one; a file of somebody who joined stays without.
    if !owns_chat(&app) {
        require_draft_owner(&app, &record)?;
        return Ok(Json(metadata(&record)));
    }
    if record["preview"] != true {
        return Ok(Json(metadata(&record)));
    }
    if !record["run_id"].is_null() {
        return Err(conflict("Sent attachment is immutable"));
    }
    if !record["text"].as_str().unwrap_or("").is_empty() {
        return Ok(Json(metadata(&record)));
    }
    // The running model reads the image itself; there is no separate image-reading model.
    let run = media_lane::lane_run(&app, &sid, model_selection::ModelRole::Standard).await?;
    let catalog = app
        .store
        .agent_model_catalog(run["agent_id"].as_str().unwrap_or(""))
        .await?;
    let entry = run["selection_plan"]["candidates"][0]["entry_id"]
        .as_str()
        .unwrap_or("");
    if !catalog
        .entries
        .get(entry)
        .is_some_and(|e| e.capabilities.contains("vision"))
    {
        return Err(conflict("This chat's model can't read images"));
    }
    let description = media_lane::lane_answer(
        &app,
        &run,
        files::describe_input(&app.store.attachment_with_data(record).await?),
        files::DESCRIBE_INSTRUCTIONS,
    )
    .await?;
    let _guard = app.gate.lock().await;
    let mut current = lookup(&app, &sid, &aid).await?;
    if !current["run_id"].is_null() {
        return Err(conflict(
            "Attachment was sent before its description finished",
        ));
    }
    current["text"] = json!(description);
    current["described_by"] = run["selection_plan"]["candidates"][0]["entry_id"].clone();
    app.store.put(&attachment_key(&aid), &current).await?;
    Ok(Json(metadata(&current)))
}
#[cfg(test)]
mod shared_upload_tests {
    use super::*;
    use base64::{engine::general_purpose::STANDARD, Engine};
    #[tokio::test]
    async fn a_capture_is_readable_across_one_conversation_tree_only() {
        let (_root, app) = crate::runtime_tests::fixture().await;
        for sid in ["parent", "child", "stranger"] {
            app.store
                .put(
                    &key("session", sid),
                    &json!({"id":sid,"agent_id":"shared_default","status":"active"}),
                )
                .await
                .unwrap();
        }
        app.store
            .put(
                "core_spawn_origin:child",
                &json!({"parent_session_id":"parent","root_session_id":"parent","depth":1}),
            )
            .await
            .unwrap();
        let aid = crate::uuid();
        app.store
            .put(
                &attachment_key(&aid),
                &json!({"id":aid,"session_id":"child","media_type":"image/png","preview":true}),
            )
            .await
            .unwrap();
        assert!(
            lookup_in_tree(&app, "parent", &aid).await.is_ok(),
            "a parent inspects what its child captured"
        );
        assert!(lookup_in_tree(&app, "child", &aid).await.is_ok());
        assert!(
            lookup_in_tree(&app, "stranger", &aid).await.is_err(),
            "another conversation tree cannot"
        );
    }

    #[tokio::test]
    async fn unsent_uploads_are_private_to_uploader_then_shared_when_sent() {
        let (_root, app) = crate::runtime_tests::fixture().await;
        let sid = "shared-upload";
        let aid = crate::uuid();
        app.store
            .put(
                &key("session", sid),
                &json!({"id":sid,"agent_id":"shared_default","status":"active"}),
            )
            .await
            .unwrap();
        let mut uploader = app.clone();
        uploader.chat_actor = Some("alice".into());
        let input = json!({"client_upload_id":aid,"name":"draft.txt","media_type":"text/plain","data":STANDARD.encode(b"private draft sentinel")});
        let _ = upload(
            State(uploader.clone()),
            Path(sid.into()),
            Json(input.clone()),
        )
        .await
        .unwrap();
        let mut record = lookup(&app, sid, &aid).await.unwrap();
        assert_eq!(record["uploader_id"], "alice");
        let content = upload_content(State(uploader.clone()), Path((sid.into(), aid.clone())))
            .await
            .unwrap();
        assert_eq!(
            axum::body::to_bytes(content.into_body(), 1024)
                .await
                .unwrap()
                .as_ref(),
            b"private draft sentinel"
        );
        for (actor, kind) in [
            ("bob", crate::shared_chat::AccessKind::Participant),
            ("staff", crate::shared_chat::AccessKind::Observer),
        ] {
            let mut other = app.clone();
            other.chat_actor = Some(actor.into());
            other.chat_access = Some(crate::shared_chat::SessionAccess {
                actor_id: actor.into(),
                owner_id: "admin".into(),
                session_id: sid.into(),
                agent_id: "shared_default".into(),
                kind,
                viewer: webagent_chat::controls::Viewer::level("operator"),
                history: webagent_access::chat_people::HistoryFrom::Whole,
            });
            assert_eq!(
                upload_content(State(other.clone()), Path((sid.into(), aid.clone())))
                    .await
                    .unwrap_err()
                    .0,
                StatusCode::NOT_FOUND
            );
            assert_eq!(
                upload(State(other.clone()), Path(sid.into()), Json(input.clone()))
                    .await
                    .unwrap_err()
                    .0,
                StatusCode::CONFLICT
            );
            assert!(require_draft_owner(&other, &record).is_err());
            record["run_id"] = json!("published-message");
            app.store
                .put(&key("attachment", &aid), &record)
                .await
                .unwrap();
            assert!(
                upload_content(State(other), Path((sid.into(), aid.clone())))
                    .await
                    .is_ok()
            );
            record["run_id"] = Value::Null;
            app.store
                .put(&key("attachment", &aid), &record)
                .await
                .unwrap();
        }
        record.as_object_mut().unwrap().remove("uploader_id");
        app.store
            .put(&key("attachment", &aid), &record)
            .await
            .unwrap();
        assert!(
            upload_content(State(app.clone()), Path((sid.into(), aid.clone())))
                .await
                .is_ok()
        );
        assert_eq!(
            upload_content(State(uploader), Path((sid.into(), aid)))
                .await
                .unwrap_err()
                .0,
            StatusCode::NOT_FOUND
        );
    }
}
