//! The Issues tracker admin page's routes (docs/issue-reporting.md): every entry, one entry
//! with its occurrences and comments, `issue_write` actions for an operator with no chat
//! behind the call, and `issue_manage` actions. Administrators only.
//! Browser authentication and CSRF are inherited from api::router.
use crate::State;
use crate::{ApiError, App};
use axum::{
    extract::Path,
    http::StatusCode,
    routing::{get, post},
    Extension, Json, Router,
};
use serde_json::Value;
use webagent_issue_reporting as issues;

async fn tracker(app: &App, identity: &Value) -> Result<issues::Issues, ApiError> {
    crate::phase3_api::administrator(app, identity).await?;
    Ok(issues::Issues::open(&app.store.root).await?)
}

async fn list(
    State(app): State<App>,
    Extension(identity): Extension<Value>,
) -> Result<Json<Value>, ApiError> {
    Ok(Json(tracker(&app, &identity).await?.table().await?))
}

async fn entry(
    State(app): State<App>,
    Extension(identity): Extension<Value>,
    Path(id): Path<i64>,
) -> Result<Json<Value>, ApiError> {
    tracker(&app, &identity)
        .await?
        .get(id)
        .await?
        .map(Json)
        .ok_or_else(|| ApiError(StatusCode::NOT_FOUND, "No such issue".into()))
}

async fn manage(
    State(app): State<App>,
    Extension(identity): Extension<Value>,
    Json(args): Json<issues::ManageArgs>,
) -> Result<Json<Value>, ApiError> {
    let store = tracker(&app, &identity).await?;
    if let Some(reason) = issues::check_manage(&args) {
        return Err(ApiError(StatusCode::BAD_REQUEST, reason));
    }
    let user = identity["_user_id"].as_str().unwrap_or("");
    Ok(Json(store.manage(&args, user).await?))
}

/// An `issue_write` action for an operator with no chat behind the call: the same argument
/// object, checks and store functions the tool uses, with an empty session id on filings.
async fn write(
    State(app): State<App>,
    Extension(identity): Extension<Value>,
    Json(mut args): Json<issues::WriteArgs>,
) -> Result<Json<Value>, ApiError> {
    let store = tracker(&app, &identity).await?;
    issues::strip_invisible(&mut args);
    if let Some(reason) = issues::check_write(&args) {
        return Err(ApiError(StatusCode::BAD_REQUEST, reason));
    }
    let user = identity["_user_id"].as_str().unwrap_or("");
    let missing = |entry: i64| {
        ApiError(
            StatusCode::NOT_FOUND,
            format!("No entry is numbered {entry}"),
        )
    };
    let output = match args.action.trim() {
        "submit" => store
            .submit(&args, "", user)
            .await?
            .ok_or_else(|| missing(args.add_to.unwrap_or_default()))?,
        "occurrence" => store
            .occurrence(
                args.entry.unwrap_or_default(),
                args.note.as_deref().unwrap_or(""),
                args.error_signature.as_deref().unwrap_or(""),
                "",
                user,
            )
            .await?
            .ok_or_else(|| missing(args.entry.unwrap_or_default()))?,
        _ => store
            .comment(
                args.entry.unwrap_or_default(),
                args.body.as_deref().unwrap_or(""),
                user,
            )
            .await?
            .ok_or_else(|| missing(args.entry.unwrap_or_default()))?,
    };
    Ok(Json(output))
}

pub(crate) fn router() -> Router<App> {
    Router::new()
        .route("/", get(list))
        .route("/manage", post(manage))
        .route("/write", post(write))
        .route("/{id}", get(entry))
}

/// Whether `actor` may answer report cards in chat `sid`: their live access in it reads, and they
/// are not a guest.
async fn answer_allowed(app: &App, actor: &str, sid: &str) -> bool {
    let Ok(Some(session)) = app.store.get(&format!("session:{sid}")).await else {
        return false;
    };
    let agent = session["agent_id"].as_str().unwrap_or("shared_default");
    crate::shared_chat::live_access(&app.store, actor, sid, agent)
        .await
        .is_ok_and(|access| access.principal.role != webagent_access::Role::Guest)
}

/// Files one run as a bug from the chat's "Report an issue" button (docs/issue-reporting.md): its
/// ids, status and public error text, never message text. The same error adds to its entry.
/// Answers `{entry, created}`; a second press on the same run answers `already_sent`.
pub(crate) async fn report_run(
    app: &App,
    identity: &Value,
    sid: &str,
    rid: &str,
) -> Result<Value, ApiError> {
    use issues::consent;
    let actor = crate::shared_chat::actor(app).to_owned();
    if !answer_allowed(app, &actor, sid).await {
        return Err(ApiError(
            StatusCode::FORBIDDEN,
            "Guests can't report issues.".into(),
        ));
    }
    let run = app
        .run_fields(rid)
        .await
        .ok()
        .filter(|run| run["session_id"] == sid)
        .ok_or_else(|| ApiError(StatusCode::NOT_FOUND, "Run not found".into()))?;
    let now = webagent_host_core::now() as i64;
    let tracker = webagent_issue_reporting::Issues::open(&app.store.root).await?;
    let limit = if crate::phase3_api::administrator(app, identity)
        .await
        .is_ok()
    {
        consent::DAILY_WRITES_ADMINISTRATOR
    } else {
        consent::DAILY_WRITES
    };
    if tracker
        .writes_since(&actor, consent::day_start(now))
        .await?
        >= limit
    {
        return Err(ApiError(
            StatusCode::TOO_MANY_REQUESTS,
            consent::limit_sentence(limit, now),
        ));
    }
    let status = run["status"].as_str().unwrap_or("unknown");
    let error = run["error"]
        .as_str()
        .filter(|error| !error.is_empty())
        .map(webagent_engine::runtime::failure::public_error);
    let agent = run["agent_id"].as_str().unwrap_or("shared_default");
    let args = webagent_issue_reporting::WriteArgs {
        action: "submit".into(),
        kind: Some("bug".into()),
        feature: Some("Chat".into()),
        title: Some(match error {
            Some(error) => format!(
                "Reported run: {}",
                error.chars().take(120).collect::<String>()
            ),
            None => format!("Reported run ({status}) {rid}"),
        }),
        symptom: Some(format!(
            "A person reported this reply. Run status: {status}."
        )),
        evidence: Some(format!(
            "agent {agent}, session {sid}, run {rid}, error: {}",
            error.unwrap_or("none")
        )),
        error_signature: Some(error.map_or_else(|| format!("reported run {rid}"), Into::into)),
        ..Default::default()
    };
    let item = format!("report:{rid}:{actor}");
    let filed = tracker
        .submit_sent(
            &args,
            sid,
            &actor,
            &serde_json::json!({"run_id": rid, "consent_item": item, "written_at": now}),
        )
        .await?;
    // Other entries the tracker matched are for administrators.
    let filed = filed.unwrap_or(Value::Null);
    Ok(
        serde_json::json!({"entry": filed["entry"], "created": filed["created"] == true,
        "already_sent": filed["already_sent"] == true}),
    )
}

/// The answer on a "Send this issue report?" card (docs/issue-reporting.md), for a chat whose
/// access the caller already checked: `send` files the shown report under the person's account,
/// `dont_send` drops it, `quiet` drops all of theirs in this chat and refuses later ones. Only
/// the person asked may answer, and only once: Send marks the item under the list's lock, files
/// it in one transaction and then removes it; a report being sent can't be dropped, and an
/// answer to one already filed says so (`already_sent`) instead of a bare "not found".
pub(crate) async fn consent_answer(
    app: &App,
    identity: &Value,
    sid: &str,
    id: &str,
    body: &Value,
) -> Result<Value, ApiError> {
    use issues::consent;
    let actor = crate::shared_chat::actor(app).to_owned();
    // Guests never get a card (issue_write refuses them), and this route is open to the chat
    // widget, so a guest is refused before anything is read or written, for every answer; a role
    // that can't be read is refused too. The lookup is issue_write's: live access in this chat.
    if !answer_allowed(app, &actor, sid).await {
        return Err(ApiError(
            axum::http::StatusCode::FORBIDDEN,
            "Guests can't answer issue reports.".into(),
        ));
    }
    let key = consent::key(sid);
    let now = webagent_host_core::now() as i64;
    let tracker = webagent_issue_reporting::Issues::open(&app.store.root).await?;
    let busy = || {
        ApiError(
            axum::http::StatusCode::CONFLICT,
            "This report is already being sent.".into(),
        )
    };
    // Not waiting any more: either filed (another device or a lost reply) or answered otherwise.
    let gone = |filed: bool| -> Result<Value, ApiError> {
        if filed {
            return Ok(serde_json::json!({"sent": true, "already_sent": true}));
        }
        Err(ApiError(
            axum::http::StatusCode::NOT_FOUND,
            "This report was already answered.".into(),
        ))
    };
    if consent::is_sending(app.store.get(&key).await?.as_ref(), id, &actor, now) {
        return Err(busy());
    }
    match body["answer"].as_str().unwrap_or("") {
        "quiet" => {
            app.store
                .update(&key, |list| (consent::quieted(list, &actor, now), ()))
                .await?;
            Ok(serde_json::json!({"quiet": true}))
        }
        "dont_send" => {
            // Ok(true) dropped, Ok(false) not waiting, Err being sent: all under the lock.
            let found = app
                .store
                .update(&key, |list| {
                    if consent::is_sending(list.as_ref(), id, &actor, now) {
                        return (list, Err(()));
                    }
                    let found = consent::find(list.as_ref(), id, &actor).is_some();
                    let next = if found {
                        consent::without(list, id, now)
                    } else {
                        list
                    };
                    (next, Ok(found))
                })
                .await?;
            match found {
                Err(()) => Err(busy()),
                Ok(true) => Ok(serde_json::json!({"sent": false})),
                Ok(false) => gone(tracker.filed_item(id).await?),
            }
        }
        "send" => {
            if tracker.filed_item(id).await? {
                app.store
                    .update(&key, |list| (consent::without(list, id, now), ()))
                    .await?;
                return gone(true);
            }
            let limit = if crate::phase3_api::administrator(app, identity)
                .await
                .is_ok()
            {
                consent::DAILY_WRITES_ADMINISTRATOR
            } else {
                consent::DAILY_WRITES
            };
            if tracker
                .writes_since(&actor, consent::day_start(now))
                .await?
                >= limit
            {
                return Err(ApiError(
                    axum::http::StatusCode::TOO_MANY_REQUESTS,
                    consent::limit_sentence(limit, now),
                ));
            }
            // Marked, not removed, before filing: a stop in between leaves it waiting, and
            // filing is one transaction that first looks for the item id. Two parallel Sends of different items at
            // limit-1 may both pass the check above (at most one over per tap; buttons are
            // disabled for a second after each card appears).
            let taken = app
                .store
                .update(&key, |list| consent::mark_sending(list, id, &actor, now))
                .await?;
            let Some(item) = taken else {
                return if consent::is_sending(app.store.get(&key).await?.as_ref(), id, &actor, now)
                {
                    Err(busy())
                } else {
                    gone(tracker.filed_item(id).await?)
                };
            };
            let mut args: webagent_issue_reporting::WriteArgs =
                serde_json::from_value(item["fields"].clone()).map_err(anyhow::Error::from)?;
            issues::strip_invisible(&mut args); // already stripped when queued; kept for any older item
            let meta = serde_json::json!({"written_at": item["at"], "run_id": item["run_id"],
                "consent_item": item["id"]});
            let chat = item["session_id"].as_str().unwrap_or(sid).to_owned();
            match tracker.submit_sent(&args, &chat, &actor, &meta).await {
                Ok(_) => {
                    app.store
                        .update(&key, |list| (consent::without(list, id, now), ()))
                        .await?;
                    Ok(serde_json::json!({"sent": true}))
                }
                Err(error) => {
                    tracing::warn!(error = %error, "issue report filing failed; it waits again");
                    app.store
                        .update(&key, |list| (consent::unmark_sending(list, id), ()))
                        .await?;
                    Err(error.into())
                }
            }
        }
        _ => Err(ApiError(
            axum::http::StatusCode::BAD_REQUEST,
            "answer must be send, dont_send or quiet".into(),
        )),
    }
}

#[cfg(test)]
mod tests {
    use crate::store::StoreRootExt;
    use axum::http::StatusCode;
    use serde_json::{json, Value};
    use tower::ServiceExt;
    use webagent_access_host_storage::AccessRepositoryStore;
    use webagent_accounts_host::AccountsStore;
    use webagent_chat_host_storage::SharedChatStore;
    use webagent_issue_reporting::{consent, Issues, WriteArgs};

    async fn member(app: &crate::App, name: &str) -> String {
        let account = app
            .store
            .create_user_account(name, "fixture-long-password-hash")
            .await
            .unwrap();
        let id = account["user_id"].as_str().unwrap();
        app.store
            .update_account_access(id, 1, crate::access::AccountStatus::Active, "free")
            .await
            .unwrap();
        id.into()
    }

    async fn cookie(app: &crate::App, user: &str) -> String {
        let account = app.store.account_by_id(user).await.unwrap().unwrap();
        let token = crate::uuid();
        app.store
            .put(
                &format!("auth:{}", crate::digest(&json!(token))),
                &json!({"user_id":user,"csrf":"fixture","expires":crate::now()+3600,
                    "generation":account["generation"]}),
            )
            .await
            .unwrap();
        format!("v3_session={token}")
    }

    /// `(status, body)` of one request through the whole app router.
    async fn call(
        app: &crate::App,
        method: &str,
        url: &str,
        cookie: &str,
        body: Value,
    ) -> (StatusCode, Value) {
        let request = axum::http::Request::builder()
            .method(method)
            .uri(url)
            .header("cookie", cookie)
            .header("content-type", "application/json")
            .header("x-csrf-token", "fixture")
            .body(axum::body::Body::from(body.to_string()))
            .unwrap();
        let response = crate::router(app.clone()).oneshot(request).await.unwrap();
        let status = response.status();
        let bytes = axum::body::to_bytes(response.into_body(), 4 * 1024 * 1024)
            .await
            .unwrap();
        (
            status,
            serde_json::from_slice(&bytes).unwrap_or(Value::Null),
        )
    }

    /// Queues one report for `asked` in the chat owner's waiting list, as `issue_write` does.
    async fn queue(app: &crate::App, sid: &str, id: &str, asked: &str) {
        let args: WriteArgs = serde_json::from_value(json!({"action":"submit","kind":"bug",
            "feature":"Chat","title":format!("Report {id}"),"symptom":"The reply stopped.",
            "evidence":"Seen twice."}))
        .unwrap();
        let now = webagent_host_core::now() as i64;
        let item = consent::item(id, asked, now, "run-1", sid, &args);
        let added = app
            .store
            .update(&consent::key(sid), |list| consent::add(list, item, now))
            .await
            .unwrap();
        assert!(added.is_ok());
    }

    async fn entries(app: &crate::App) -> Vec<Value> {
        let table = Issues::open(&app.store.root)
            .await
            .unwrap()
            .table()
            .await
            .unwrap();
        table["entries"].as_array().cloned().unwrap_or_default()
    }

    #[tokio::test]
    async fn a_guest_is_refused_every_answer_before_anything_changes() {
        let (_root, app) = crate::runtime_tests::fixture().await;
        let guest = app.store.create_guest_account().await.unwrap()["user_id"]
            .as_str()
            .unwrap()
            .to_owned();
        let own = app.store.for_user(&guest).await.unwrap();
        let sid = "consent-guest";
        own.put(
            &format!("session:{sid}"),
            &json!({"id":sid,"agent_id":"shared_default","title":"Guest"}),
        )
        .await
        .unwrap();
        // Even a card waiting for the guest (issue_write never queues one) can't be answered.
        let mut scoped = app.clone();
        scoped.store = own.clone();
        queue(&scoped, sid, "g1", &guest).await;
        let before = own.get(&consent::key(sid)).await.unwrap();
        // Straight to the handler as the guest, so the refusal is this handler's own and not an
        // earlier sign-in or chat check.
        for answer in ["send", "dont_send", "quiet"] {
            let refused = super::consent_answer(
                &scoped,
                &json!({"_user_id": guest}),
                sid,
                "g1",
                &json!({"answer": answer}),
            )
            .await
            .expect_err(answer);
            assert_eq!(refused.0, StatusCode::FORBIDDEN, "{answer}");
        }
        assert_eq!(own.get(&consent::key(sid)).await.unwrap(), before);
        assert!(entries(&app).await.is_empty());
    }

    /// The answer route and the snapshot's `issue_reports`, through HTTP: the person asked sees
    /// the waiting report; someone else in the chat sees none and can't answer it; Don't send
    /// files nothing; Send files exactly one entry under the person's account, and a second Send
    /// says it was already sent and adds nothing.
    #[tokio::test]
    async fn the_person_asked_answers_once_and_nobody_else_can() {
        let (_root, app) = crate::runtime_tests::fixture().await;
        let mia = member(&app, "consent-mia").await;
        let sid = "consent-http";
        app.store
            .put(
                &format!("session:{sid}"),
                &json!({"id":sid,"agent_id":"shared_default","title":"Consent"}),
            )
            .await
            .unwrap();
        app.store
            .register_shared_session("admin", sid, "shared_default")
            .await
            .unwrap();
        assert!(app.store.shared_join(sid, &mia).await.unwrap());
        let (mia_cookie, admin_cookie) = (cookie(&app, &mia).await, cookie(&app, "admin").await);
        let answer = |id: &str| format!("/api/v3/sessions/{sid}/issue-reports/{id}");
        queue(&app, sid, "r1", &mia).await;

        let (status, snapshot) = call(
            &app,
            "GET",
            &format!("/api/v3/sessions/{sid}"),
            &mia_cookie,
            json!({}),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(snapshot["issue_reports"]["items"][0]["id"], "r1");
        assert_eq!(snapshot["issue_reports"]["count"], 1);
        let (status, snapshot) = call(
            &app,
            "GET",
            &format!("/api/v3/sessions/{sid}"),
            &admin_cookie,
            json!({}),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert!(
            snapshot.get("issue_reports").is_none(),
            "someone else sees no card"
        );

        // Someone else in the chat (here its owner) can't send it, and nothing is filed.
        let (status, _) = call(
            &app,
            "POST",
            &answer("r1"),
            &admin_cookie,
            json!({"answer":"send"}),
        )
        .await;
        assert_eq!(status, StatusCode::NOT_FOUND);
        assert!(entries(&app).await.is_empty());

        // Don't send drops it and files nothing.
        let (status, reply) = call(
            &app,
            "POST",
            &answer("r1"),
            &mia_cookie,
            json!({"answer":"dont_send"}),
        )
        .await;
        assert_eq!((status, reply), (StatusCode::OK, json!({"sent": false})));
        assert!(entries(&app).await.is_empty());
        let (_, snapshot) = call(
            &app,
            "GET",
            &format!("/api/v3/sessions/{sid}"),
            &mia_cookie,
            json!({}),
        )
        .await;
        assert!(snapshot.get("issue_reports").is_none());

        // Send files exactly one entry under her account; sending again adds nothing.
        queue(&app, sid, "r2", &mia).await;
        let (status, reply) = call(
            &app,
            "POST",
            &answer("r2"),
            &mia_cookie,
            json!({"answer":"send"}),
        )
        .await;
        assert_eq!((status, reply), (StatusCode::OK, json!({"sent": true})));
        let filed = entries(&app).await;
        assert_eq!(filed.len(), 1);
        assert_eq!(filed[0]["created_by"], mia.as_str());
        assert_eq!(filed[0]["title"], "Report r2");
        let (status, reply) = call(
            &app,
            "POST",
            &answer("r2"),
            &mia_cookie,
            json!({"answer":"send"}),
        )
        .await;
        assert_eq!(
            (status, reply),
            (StatusCode::OK, json!({"sent": true, "already_sent": true}))
        );
        assert_eq!(entries(&app).await.len(), 1);
    }
}
