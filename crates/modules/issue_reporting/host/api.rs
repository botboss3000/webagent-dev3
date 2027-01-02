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
        .route("/{id}/proposal", post(proposal_review))
}

/// Who may propose an ability (docs/ability-proposals.md): a person's own sign-in, not a guest
/// (a test account signs in only with its test credential, so it is refused here too), on an
/// agent they manage. Widgets, agent browsers, outside agents and an agent's members are refused.
async fn proposer(app: &App, identity: &Value, agent: Option<&str>) -> Result<String, ApiError> {
    use webagent_access_host_storage::AccessRepositoryStore;
    let refused = || {
        ApiError(
            StatusCode::FORBIDDEN,
            "Proposals need your own account".into(),
        )
    };
    let user = identity["_user_id"]
        .as_str()
        .filter(|user| !user.is_empty());
    let Some(user) = user else {
        return Err(ApiError(
            StatusCode::UNAUTHORIZED,
            "Sign in required".into(),
        ));
    };
    if identity["_credential"] != "person" || identity["_role"] == "guest" {
        return Err(refused());
    }
    if let Some(agent) = agent {
        if app.store.agent_authority(user, agent).await?["can_manage"] != true {
            return Err(refused());
        }
    }
    Ok(user.to_owned())
}

/// `GET /api/v3/ability-proposals`: the caller's own proposals only.
async fn own_proposals(
    State(app): State<App>,
    Extension(identity): Extension<Value>,
) -> Result<Json<Value>, ApiError> {
    let user = proposer(&app, &identity, None).await?;
    let store = issues::Issues::open(&app.store.root).await?;
    Ok(Json(serde_json::json!({
        "proposals": store.own_proposals(&user).await?,
    })))
}

/// The live limit of open proposals per user (`config/issue_reporting/proposals.json`); an
/// edit that does not validate keeps the last good version, and the shipped default applies
/// when none was ever readable.
fn open_limit() -> i64 {
    webagent_configuration::live::parsed(
        issues::proposals::LIVE,
        16 * 1024,
        issues::proposals::Settings::parse,
    )
    .map_or(issues::proposals::DEFAULT_OPEN_LIMIT, |settings| {
        settings.open_per_user
    })
}

/// `POST /api/v3/ability-proposals`: file the New ability form as a tracker entry.
async fn propose(
    State(app): State<App>,
    Extension(identity): Extension<Value>,
    Json(form): Json<issues::proposals::Proposal>,
) -> Result<Json<Value>, ApiError> {
    let form = issues::proposals::check(&form)
        .map_err(|reason| ApiError(StatusCode::BAD_REQUEST, reason))?;
    let user = proposer(&app, &identity, Some(&form.agent)).await?;
    let store = issues::Issues::open(&app.store.root).await?;
    match store.propose(&form, &user, open_limit()).await? {
        Ok(filed) => Ok(Json(filed)),
        Err(issues::proposals::Limit(limit)) => Err(ApiError(
            StatusCode::TOO_MANY_REQUESTS,
            format!("You already have {limit} open proposals. Wait until one is done or declined."),
        )),
    }
}

/// `POST /api/v3/admin/issues/{id}/proposal`: an administrator sets the stage every proposer
/// sees (with a reason they may read) and where the proposal is placed.
#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Review {
    #[serde(default)]
    stage: Option<String>,
    #[serde(default)]
    reason: String,
    #[serde(default)]
    placement: Option<String>,
    #[serde(default)]
    placement_reason: String,
}

async fn proposal_review(
    State(app): State<App>,
    Extension(identity): Extension<Value>,
    Path(id): Path<i64>,
    Json(review): Json<Review>,
) -> Result<Json<Value>, ApiError> {
    let store = tracker(&app, &identity).await?;
    let bad = |error: anyhow::Error| ApiError(StatusCode::BAD_REQUEST, error.to_string());
    let mut changed = true;
    if let Some(stage) = review.stage.as_deref() {
        changed &= store
            .set_stage(id, stage, &review.reason)
            .await
            .map_err(bad)?;
    }
    if let Some(placement) = review.placement.as_deref() {
        changed &= store
            .set_placement(id, placement, &review.placement_reason)
            .await
            .map_err(bad)?;
    }
    if !changed {
        return Err(ApiError(
            StatusCode::NOT_FOUND,
            "No proposal is numbered that".into(),
        ));
    }
    Ok(Json(
        serde_json::json!({"entry": id, "proposers": store.proposers(id).await?}),
    ))
}

/// The signed-in proposal routes (docs/ability-proposals.md).
pub(crate) fn proposals_router() -> Router<App> {
    Router::new().route("/ability-proposals", get(own_proposals).post(propose))
}

/// Who answers report cards or presses Report an issue in a chat: its agent and whether the
/// person is a guest (a visitor, signed in with no account of their own).
struct Reporter {
    agent: String,
    guest: bool,
    /// Whether the person's capability level has Issue Reporting now (the saved level, read
    /// live with their access).
    filing_on: bool,
}

/// `actor`'s standing in chat `sid`, or `None` when their live access in it doesn't read (no
/// such chat, or no access). The tool's dispatch and the button's control check the level where
/// a report starts; a guest's Send checks it again (`filing_on`), so a level turned off after a
/// card was queued files nothing.
async fn reporter(app: &App, actor: &str, sid: &str) -> Option<Reporter> {
    let session = app.store.get(&format!("session:{sid}")).await.ok()??;
    let agent = session["agent_id"]
        .as_str()
        .unwrap_or("shared_default")
        .to_owned();
    let access = crate::shared_chat::live_access(&app.store, actor, sid, &agent)
        .await
        .ok()?;
    Some(Reporter {
        guest: access.principal.role == webagent_access::Role::Guest,
        filing_on: access.capability_level.ability_enabled("issue_reporting"),
        agent,
    })
}

/// Refuses one more report from a guest past their own daily limit or the daily limit all
/// guests of the agent share (`request_limits` in the access policy, docs/issue-reporting.md).
async fn within_visitor_limits(
    app: &App,
    tracker: &issues::Issues,
    actor: &str,
    agent: &str,
    now: i64,
) -> Result<(), ApiError> {
    use issues::consent;
    let limits = crate::request_limits::limits(app);
    let today = consent::day_start(now);
    let own = i64::from(limits.guest_issue_reports_per_day).min(consent::DAILY_WRITES);
    if tracker.writes_since(actor, today).await? >= own {
        return Err(ApiError(
            StatusCode::TOO_MANY_REQUESTS,
            consent::limit_sentence(own, now),
        ));
    }
    let shared = i64::from(limits.guest_issue_reports_per_agent_per_day);
    if tracker.visitor_filings_since(agent, today).await? >= shared {
        return Err(ApiError(
            StatusCode::TOO_MANY_REQUESTS,
            consent::visitors_limit_sentence(now),
        ));
    }
    Ok(())
}

/// Files one run as a bug from the chat's "Report an issue" button (docs/issue-reporting.md): its
/// ids, status and public error text, never message text. The same error adds to its entry.
/// Answers `{created}` (and `entry` for an administrator); a second press on the same run answers `already_sent`. With `note`
/// it adds those words to the report this person already filed for the run, and answers `{noted}`.
pub(crate) async fn report_run(
    app: &App,
    identity: &Value,
    sid: &str,
    rid: &str,
    note: Option<&str>,
) -> Result<Value, ApiError> {
    use issues::consent;
    let actor = crate::shared_chat::actor(app).to_owned();
    // The route already checked the person's level holds Report an issue (a guest included).
    let Some(reporter) = reporter(app, &actor, sid).await else {
        return Err(ApiError(
            StatusCode::FORBIDDEN,
            "You can't report issues in this chat.".into(),
        ));
    };
    let run = app
        .run_fields(rid)
        .await
        .ok()
        .filter(|run| run["session_id"] == sid)
        .ok_or_else(|| ApiError(StatusCode::NOT_FOUND, "Run not found".into()))?;
    let now = webagent_host_core::now() as i64;
    let tracker = webagent_issue_reporting::Issues::open(&app.store.root).await?;
    let administrator = crate::phase3_api::administrator(app, identity)
        .await
        .is_ok();
    let limit = if administrator {
        consent::DAILY_WRITES_ADMINISTRATOR
    } else {
        consent::DAILY_WRITES
    };
    if reporter.guest {
        within_visitor_limits(app, &tracker, &actor, &reporter.agent, now).await?;
    }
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
    let item = format!("report:{rid}:{actor}");
    if let Some(note) = note {
        let mut words = webagent_issue_reporting::WriteArgs {
            note: Some(note.to_owned()),
            ..Default::default()
        };
        webagent_issue_reporting::strip_invisible(&mut words);
        let note = words.note.unwrap_or_default();
        let length = note.trim().chars().count();
        if length == 0 || length > webagent_issue_reporting::REPORT_NOTE_LIMIT {
            return Err(ApiError(
                StatusCode::BAD_REQUEST,
                format!(
                    "Write a note of up to {} characters.",
                    webagent_issue_reporting::REPORT_NOTE_LIMIT
                ),
            ));
        }
        // An administrator's agent reads the note with the entry.
        crate::manager::admit_text(app, sid, &note).await?;
        if !tracker.note_sent(&item, &note, &actor).await? {
            return Err(ApiError(
                StatusCode::NOT_FOUND,
                "Report the message first, then add a note.".into(),
            ));
        }
        return Ok(serde_json::json!({"noted": true}));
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
    let mut meta = serde_json::json!({"run_id": rid, "consent_item": item, "written_at": now});
    if reporter.guest {
        meta["visitor_agent"] = serde_json::json!(reporter.agent);
    }
    let filed = tracker.submit_sent(&args, sid, &actor, &meta).await?;
    // Other entries the tracker matched are for administrators: a report that joined an
    // existing entry would otherwise tell anyone else that entry's number.
    let filed = filed.unwrap_or(Value::Null);
    let mut answer = serde_json::json!({"created": filed["created"] == true,
        "already_sent": filed["already_sent"] == true});
    if administrator {
        answer["entry"] = filed["entry"].clone();
    }
    Ok(answer)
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
    // This route is open to the chat widget: a caller whose live access in this chat can't be
    // read is refused before anything is read or written. A guest answers their own cards like
    // anyone else; their Send also meets the visitor limits below.
    let Some(reporter) = reporter(app, &actor, sid).await else {
        return Err(ApiError(
            axum::http::StatusCode::FORBIDDEN,
            "You can't answer issue reports in this chat.".into(),
        ));
    };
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
            if reporter.guest {
                if !reporter.filing_on {
                    return Err(ApiError(
                        axum::http::StatusCode::FORBIDDEN,
                        "Issue reports are off for visitors of this agent; nothing was sent."
                            .into(),
                    ));
                }
                within_visitor_limits(app, &tracker, &actor, &reporter.agent, now).await?;
            }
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
            let mut meta = serde_json::json!({"written_at": item["at"], "run_id": item["run_id"],
                "consent_item": item["id"]});
            if reporter.guest {
                meta["visitor_agent"] = serde_json::json!(reporter.agent);
            }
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
    use webagent_access_host_storage::AccountsInit;
    use webagent_access_host_storage::CapabilityStore;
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
        let token = crate::runtime_tests::new_cookie();
        app.store
            .put_account_doc(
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

    /// A guest's own chat with the main agent, with `cards` reports waiting for them.
    async fn guest_chat(app: &crate::App, sid: &str, cards: &[&str]) -> (String, crate::App) {
        let guest = app.store.create_guest_account().await.unwrap()["user_id"]
            .as_str()
            .unwrap()
            .to_owned();
        // Admitted as the widget's guest route does it: open registration and a caller membership.
        app.store.set_registration_policy("open").unwrap();
        app.store
            .set_agent_membership(
                &guest,
                "shared_default",
                crate::access::Relationship::Caller,
                0,
            )
            .await
            .unwrap();
        let own = app.store.for_user(&guest).await.unwrap();
        own.put(
            &format!("session:{sid}"),
            &json!({"id":sid,"agent_id":"shared_default","title":"Guest"}),
        )
        .await
        .unwrap();
        visitors_may_report(app, true).await;
        let mut scoped = app.clone();
        scoped.store = own;
        for card in cards {
            queue(&scoped, sid, card, &guest).await;
        }
        (guest, scoped)
    }

    /// Saves Issue Reporting on (or off) for the main agent's Member and Visitor levels, as the
    /// Abilities page does. Turning it on saves the Operator level on first: a lower level never
    /// sees more than the one above it, and the test fixture saves it off there.
    async fn visitors_may_report(app: &crate::App, on: bool) {
        let exposure = if on {
            crate::access::capabilities::Exposure::Loaded
        } else {
            crate::access::capabilities::Exposure::Off
        };
        let levels: &[&str] = if on {
            &["operator", "member", "visitor"]
        } else {
            &["member", "visitor"]
        };
        for &id in levels {
            let levels = app.store.capability_levels("shared_default").await.unwrap();
            let mut level = levels.levels[id].clone();
            level
                .ability_exposure
                .insert("issue_reporting".into(), exposure);
            app.store
                .save_capability_level("shared_default", level, levels.revision)
                .await
                .unwrap();
        }
    }

    /// The level is checked again at a guest's Send: turned off after the card was queued, the
    /// report is not filed and the card keeps waiting; turned back on, it is sent.
    #[tokio::test]
    async fn a_guests_send_follows_the_level_saved_now() {
        let (_root, app) = crate::runtime_tests::fixture().await;
        let sid = "consent-guest-off";
        let (guest, scoped) = guest_chat(&app, sid, &["g1"]).await;
        visitors_may_report(&app, false).await;
        let refused = answer(&scoped, &guest, sid, "g1", "send")
            .await
            .expect_err("off");
        assert_eq!(refused.0, StatusCode::FORBIDDEN);
        assert!(entries(&app).await.is_empty());
        visitors_may_report(&app, true).await;
        assert_eq!(
            answer(&scoped, &guest, sid, "g1", "send").await.unwrap()["sent"],
            true
        );
        assert_eq!(entries(&app).await.len(), 1);
    }

    async fn answer(
        app: &crate::App,
        user: &str,
        sid: &str,
        id: &str,
        answer: &str,
    ) -> Result<Value, crate::ApiError> {
        super::consent_answer(
            app,
            &json!({"_user_id": user}),
            sid,
            id,
            &json!({"answer": answer}),
        )
        .await
    }

    /// A guest answers their own cards: Don't send files nothing, Send files under the guest's
    /// id with the agent as `visitor_agent`, and the fourth Send of the day meets the visitor
    /// limit (`request_limits.guest_issue_reports_per_day`, 3) with the card still waiting.
    #[tokio::test]
    async fn a_guest_sends_their_own_reports_up_to_the_visitor_limit() {
        let (_root, app) = crate::runtime_tests::fixture().await;
        let sid = "consent-guest";
        let (guest, scoped) = guest_chat(&app, sid, &["g0", "g1", "g2", "g3", "g4"]).await;
        assert_eq!(
            answer(&scoped, &guest, sid, "g0", "dont_send")
                .await
                .unwrap()["sent"],
            false
        );
        assert!(entries(&app).await.is_empty());
        for id in ["g1", "g2", "g3"] {
            assert_eq!(
                answer(&scoped, &guest, sid, id, "send").await.unwrap()["sent"],
                true
            );
        }
        let refused = answer(&scoped, &guest, sid, "g4", "send")
            .await
            .expect_err("over");
        assert_eq!(refused.0, StatusCode::TOO_MANY_REQUESTS);
        let waiting = scoped.store.get(&consent::key(sid)).await.unwrap();
        assert_eq!(
            consent::for_requester(waiting.as_ref(), &guest, webagent_host_core::now() as i64)
                .len(),
            1
        );
        let tracker = Issues::open(&app.store.root).await.unwrap();
        assert_eq!(
            tracker
                .visitor_filings_since("shared_default", 0)
                .await
                .unwrap(),
            3
        );
        assert_eq!(tracker.writes_since(&guest, 0).await.unwrap(), 3);
    }

    /// All guests of one agent share a daily limit
    /// (`request_limits.guest_issue_reports_per_agent_per_day`, 30): past it a new guest's Send
    /// is refused and files nothing.
    #[tokio::test]
    async fn an_agents_guests_share_one_daily_limit() {
        let (_root, app) = crate::runtime_tests::fixture().await;
        let tracker = Issues::open(&app.store.root).await.unwrap();
        for n in 0..30 {
            let args: WriteArgs = serde_json::from_value(json!({"action":"submit","kind":"bug",
                "feature":"Chat","title":format!("Earlier visitor {n}"),"symptom":"x","evidence":"y"}))
            .unwrap();
            let meta =
                json!({"consent_item": format!("{n:032}"), "visitor_agent": "shared_default"});
            tracker
                .submit_sent(&args, "", &format!("old-guest-{n}"), &meta)
                .await
                .unwrap();
        }
        let sid = "consent-guest-late";
        let (guest, scoped) = guest_chat(&app, sid, &["late"]).await;
        let refused = answer(&scoped, &guest, sid, "late", "send")
            .await
            .expect_err("full");
        assert_eq!(refused.0, StatusCode::TOO_MANY_REQUESTS);
        assert_eq!(tracker.writes_since(&guest, 0).await.unwrap(), 0);
    }

    /// The card says plainly that a guest's report carries no name.
    #[test]
    fn the_card_says_under_what_name_a_report_is_sent() {
        assert!(consent::sent_as_sentence(true).contains("no name or email"));
        assert!(consent::sent_as_sentence(false).starts_with("Sent under your account name"));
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
        crate::runtime_tests::share_chats(&app, true).await;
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

/// Script errors a signed-in person's page reports (web/boot/boot.js, web/shell/script-errors.js;
/// docs/issue-reporting.md, "System failures"). Nothing from the browser is trusted as text:
/// the file must be one the running release serves, the type one of [`SCRIPT_ERROR_TYPES`].
#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct ScriptError {
    file: String,
    line: u32,
    column: u32,
    #[serde(rename = "type")]
    kind: String,
}

/// Standard JavaScript error names, and `rejection` for a promise rejected with a non-error.
const SCRIPT_ERROR_TYPES: [&str; 10] = [
    "Error",
    "TypeError",
    "ReferenceError",
    "RangeError",
    "SyntaxError",
    "URIError",
    "EvalError",
    "AggregateError",
    "DOMException",
    "rejection",
];
/// Reports one account may send in an hour; the rest are dropped.
const SCRIPT_ERRORS_PER_HOUR: u32 = 30;
/// Largest body the route reads.
const SCRIPT_ERROR_BODY_LIMIT: usize = 1024;
static SCRIPT_ERROR_COUNTS: std::sync::Mutex<std::collections::BTreeMap<String, (u64, u32)>> =
    std::sync::Mutex::new(std::collections::BTreeMap::new());

/// `file` when it is exactly a file of the running release's `web/` folder, else None.
fn served_script(web_root: &std::path::Path, file: &str) -> Option<String> {
    let relative = file.strip_prefix("/web/")?;
    let shaped = file.len() <= 200
        && (relative.ends_with(".js") || relative.ends_with(".mjs"))
        && relative
            .split('/')
            .all(|part| !part.is_empty() && part != "." && part != "..")
        && relative
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-' | '/'));
    (shaped && web_root.join(relative).is_file()).then(|| file.to_owned())
}

/// `kind` when it is a standard error name, else `Error`.
fn script_error_type(kind: &str) -> &'static str {
    SCRIPT_ERROR_TYPES
        .iter()
        .find(|known| **known == kind)
        .copied()
        .unwrap_or("Error")
}

/// Whether `account` may send one more report in clock hour `hour`.
fn under_script_error_limit(
    counts: &mut std::collections::BTreeMap<String, (u64, u32)>,
    account: &str,
    hour: u64,
) -> bool {
    let entry = counts.entry(account.to_owned()).or_insert((hour, 0));
    if entry.0 != hour {
        *entry = (hour, 0);
    }
    entry.1 = entry.1.saturating_add(1);
    entry.1 <= SCRIPT_ERRORS_PER_HOUR
}

async fn script_error(
    Extension(identity): Extension<Value>,
    Json(report): Json<ScriptError>,
) -> StatusCode {
    use webagent_issue_reporting::system;
    let Some(user) = identity["_user_id"].as_str() else {
        return StatusCode::FORBIDDEN;
    };
    let owner = match identity["_role"].as_str() {
        Some("guest") => return StatusCode::FORBIDDEN,
        Some("administrator") => system::Owner::Administrator,
        _ => system::Owner::Account {
            account: user.to_owned(),
            agent: None,
        },
    };
    let hour = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_secs() / 3_600);
    let allowed = under_script_error_limit(
        &mut SCRIPT_ERROR_COUNTS
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner),
        user,
        hour,
    );
    let web_root = webagent_webapp::pages::release_web_root();
    // An unknown file (an extension, another site, made-up text) is dropped, not filed.
    if let (true, Some(file)) = (allowed, served_script(&web_root, &report.file)) {
        system::report(system::Report {
            source: "a web page",
            feature: "Web pages",
            kind: "bug",
            priority: "normal",
            place: format!("script error at {file}"),
            cause: script_error_type(&report.kind).to_owned(),
            meta: serde_json::json!({"line": report.line, "column": report.column}),
            owner,
            // Like a log error: filed on its second sighting within seven days, so a one-off
            // (a stale tab, a flaky extension) is not; the line and column tell apart two
            // errors of one file.
            open: webagent_issue_reporting::Open::ON_REPEAT,
            sighting: format!("{}:{}", report.line, report.column),
        });
    }
    StatusCode::NO_CONTENT
}

/// The signed-in route pages send script errors to (any account but a guest; CSRF applies).
pub(crate) fn script_errors_router() -> Router<App> {
    Router::new().route(
        "/diagnostics/script-errors",
        post(script_error).layer(axum::extract::DefaultBodyLimit::max(
            SCRIPT_ERROR_BODY_LIMIT,
        )),
    )
}

#[cfg(test)]
mod script_error_tests {
    use super::*;

    #[test]
    /// Only a file the release serves is kept: not an unknown path, a path outside web/, a
    /// non-script or free text.
    fn only_served_scripts_are_kept() {
        let root = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(root.path().join("shell")).unwrap();
        std::fs::write(root.path().join("shell/shell.js"), "").unwrap();
        assert_eq!(
            served_script(root.path(), "/web/shell/shell.js").as_deref(),
            Some("/web/shell/shell.js")
        );
        for file in [
            "/web/shell/missing.js",
            "/web/../secret.js",
            "/other/shell.js",
            "/web/shell/shell.css",
            "/web/a person's note.js",
            "",
        ] {
            assert!(served_script(root.path(), file).is_none(), "{file}");
        }
    }

    #[test]
    /// A made-up type becomes Error; standard names and rejection stay.
    fn only_standard_error_types_are_kept() {
        assert_eq!(script_error_type("TypeError"), "TypeError");
        assert_eq!(script_error_type("rejection"), "rejection");
        assert_eq!(script_error_type("Card 4111 failed"), "Error");
    }

    #[test]
    /// The 31st report of an hour is dropped; a new hour starts over.
    fn reports_are_limited_per_account_and_hour() {
        let mut counts = std::collections::BTreeMap::new();
        assert!((0..30).all(|_| under_script_error_limit(&mut counts, "a", 7)));
        assert!(!under_script_error_limit(&mut counts, "a", 7));
        assert!(under_script_error_limit(&mut counts, "b", 7));
        assert!(under_script_error_limit(&mut counts, "a", 8));
    }
}
