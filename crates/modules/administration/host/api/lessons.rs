#![cfg(all(unix, feature = "administrator"))]
//! Admin > Builds > Lessons: the build-lesson lists, the lesson file save and the decisions on
//! flags and candidates. The broker owns the live lists, the flags and the candidate counts;
//! only administrators reach these routes (the router adds administrator auth and CSRF, and the
//! broker checks administrator again).
use super::*;
use crate::tools::administrator::Host;
use axum::http::StatusCode;
use serde_json::{json, Value};
use webagent_administration_host::dashboard;

/// The live lesson file, like `config/system/build-audit.json`.
const PATH: &str = "config/system/build-lessons.json";
const LIVE_LIMIT: u64 = 4 * 1024 * 1024;

/// The lesson administrator routes; the caller adds administrator authentication and CSRF.
pub(super) fn admin_router() -> Router<App> {
    Router::new()
        .route("/admin/lessons", get(read).put(save))
        .route("/admin/lessons/flags/{id}/decide", post(decide_flag))
        .route("/admin/lessons/candidates", post(candidate_state))
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct SaveBody {
    text: String,
    expected_digest: String,
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct DecideBody {
    decision: String,
    #[serde(default)]
    reply: Option<String>,
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct CandidateBody {
    key: String,
    state: String,
    #[serde(default)]
    note: Option<String>,
}

fn bad(message: &str) -> ApiError {
    ApiError(StatusCode::BAD_REQUEST, message.into())
}

fn too_large() -> ApiError {
    ApiError(StatusCode::PAYLOAD_TOO_LARGE, "File too large".into())
}

fn text_digest(bytes: &[u8]) -> String {
    webagent_configuration::digest(&json!(String::from_utf8_lossy(bytes)))
}

/// Check one lesson-file text and its digest fence against the current bytes; returns the
/// bytes to store (always ending in a newline). JSON is parsed and validated here, before
/// any save, and a stale digest is refused with a conflict.
fn checked_lesson_text(
    text: &str,
    expected_digest: &str,
    current: &[u8],
) -> Result<Vec<u8>, ApiError> {
    if text.len() as u64 > LIVE_LIMIT {
        return Err(too_large());
    }
    let value: Value = serde_json::from_str(text).map_err(|_| bad("Invalid JSON"))?;
    webagent_configuration::build_lessons::validate(&value)
        .map_err(|error| bad(&format!("Invalid configuration: {error:#}")))?;
    if expected_digest.len() != 64 || !expected_digest.bytes().all(|byte| byte.is_ascii_hexdigit())
    {
        return Err(bad("expected_digest must be 64 hexadecimal characters"));
    }
    if text_digest(current) != expected_digest {
        return Err(ApiError(
            StatusCode::CONFLICT,
            "File changed; reload before saving".into(),
        ));
    }
    let mut bytes = text.as_bytes().to_vec();
    if !bytes.ends_with(b"\n") {
        bytes.push(b'\n');
    }
    Ok(bytes)
}

/// The three Builds page lists, open flags, suggested candidates and broken entries.
pub(crate) async fn read(State(app): State<App>) -> Api {
    Ok(Json(
        dashboard::lessons(&Host(&app), json!({"action": "lesson_admin", "op": "list"})).await?,
    ))
}

/// Save the lesson file with the same digest fence and live committer as other configuration.
pub(crate) async fn save(State(app): State<App>, Json(body): Json<SaveBody>) -> Api {
    let _guard = app.gate.lock().await;
    let current = crate::live_files::current(PATH, LIVE_LIMIT)
        .map_err(|_| bad("The lesson file is unavailable"))?;
    let bytes = checked_lesson_text(&body.text, &body.expected_digest, &current)?;
    crate::live_files::save(&app, PATH, &bytes, &current)
        .await
        .map_err(|_| {
            ApiError(
                StatusCode::CONFLICT,
                "File changed; reload before saving".into(),
            )
        })?;
    Ok(Json(json!({"digest": text_digest(&bytes)})))
}

/// Decide one open flag: retire, change wording (both after the lesson file was saved) or keep.
pub(crate) async fn decide_flag(
    State(app): State<App>,
    Path(id): Path<String>,
    Json(body): Json<DecideBody>,
) -> Api {
    if id.is_empty()
        || id.len() > 80
        || !id
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-' || byte == b'_')
    {
        return Err(bad("Invalid flag id"));
    }
    if !matches!(body.decision.as_str(), "retire" | "change" | "keep") {
        return Err(bad("decision must be retire, change or keep"));
    }
    let mut arguments = json!({
        "action": "lesson_admin", "op": "flag_decide",
        "flag_id": id, "decision": body.decision,
    });
    if let Some(reply) = body.reply {
        let reply = reply.trim();
        if reply.is_empty() || reply.chars().count() > 500 {
            return Err(bad("reply must be 1 to 500 characters"));
        }
        arguments["reply"] = json!(reply);
    }
    Ok(Json(dashboard::lessons(&Host(&app), arguments).await?))
}

/// Mark one suggested candidate as written into a lesson, fixed another way or ignored.
pub(crate) async fn candidate_state(
    State(app): State<App>,
    Json(body): Json<CandidateBody>,
) -> Api {
    if body.key.trim().is_empty() || body.key.len() > 400 {
        return Err(bad("Invalid candidate key"));
    }
    if !matches!(body.state.as_str(), "lesson" | "fixed" | "ignored") {
        return Err(bad("state must be lesson, fixed or ignored"));
    }
    let mut arguments = json!({
        "action": "lesson_admin", "op": "candidate_state",
        "key": body.key, "state": body.state,
    });
    if let Some(note) = body.note {
        let note = note.trim();
        if note.chars().count() > 500 {
            return Err(bad("note must be at most 500 characters"));
        }
        if !note.is_empty() {
            arguments["note"] = json!(note);
        }
    }
    Ok(Json(dashboard::lessons(&Host(&app), arguments).await?))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[allow(unused_imports)]
    use crate::access_test_prelude::*;
    use axum::{body::Body, extract::Request};
    use tower::ServiceExt;

    const CURRENT: &[u8] = b"{\"_instructions\":\"Hints\",\"enabled\":false,\"lessons\":[]}\n";
    const GOOD: &str = "{\"_instructions\":\"Hints\",\"enabled\":true,\"lessons\":[]}";

    #[test]
    fn a_lesson_save_checks_json_validation_and_the_digest_fence() {
        let digest = text_digest(CURRENT);
        let bytes = checked_lesson_text(GOOD, &digest, CURRENT).unwrap();
        assert_eq!(bytes, format!("{GOOD}\n").into_bytes());
        assert!(checked_lesson_text("not json", &digest, CURRENT).is_err());
        assert!(checked_lesson_text(GOOD, &"0".repeat(64), CURRENT).is_err());
        assert!(checked_lesson_text(GOOD, "short", CURRENT).is_err());
        assert!(checked_lesson_text(GOOD, &digest, b"changed\n").is_err());
        let bad_id = r#"{"_instructions":"Hints","enabled":false,"lessons":[
            {"id":"Bad ID","hint":"Fix it","state":"active","moments":["edit"],"paths":["src/x.rs"]}]}"#;
        assert!(checked_lesson_text(bad_id, &digest, CURRENT).is_err());
    }

    /// A member (not an administrator) and an anonymous caller get no lesson data or decisions.
    /// Widgets and agent browsers have no row in the credential route table (credential_routes_tests).
    #[tokio::test]
    async fn lesson_routes_refuse_anonymous_callers_and_members() {
        let (_root, app) = crate::runtime_tests::fixture().await;
        let account = app
            .store
            .create_user_account("lessons-member", "fixture-only-password-hash")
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
        let (token, csrf) = (crate::runtime_tests::new_cookie(), crate::uuid());
        app.store
            .put_account_doc(
                &format!("auth:{}", crate::digest(&json!(token))),
                &json!({"user_id": id, "generation": generation, "csrf": csrf,
                        "expires": crate::now() + 3600}),
            )
            .await
            .unwrap();
        let router = crate::router(app);
        let rows = [
            ("GET", "/api/v3/admin/lessons"),
            ("PUT", "/api/v3/admin/lessons"),
            ("POST", "/api/v3/admin/lessons/flags/fixture/decide"),
            ("POST", "/api/v3/admin/lessons/candidates"),
        ];
        for (method, path) in rows {
            let anonymous = router
                .clone()
                .oneshot(
                    Request::builder()
                        .method(method)
                        .uri(path)
                        .header("content-type", "application/json")
                        .body(Body::from("{}"))
                        .unwrap(),
                )
                .await
                .unwrap()
                .status();
            assert!(
                anonymous == StatusCode::UNAUTHORIZED || anonymous == StatusCode::FORBIDDEN,
                "anonymous {method} {path} -> {anonymous}"
            );
            let member = router
                .clone()
                .oneshot(
                    Request::builder()
                        .method(method)
                        .uri(path)
                        .header("content-type", "application/json")
                        .header("cookie", format!("v3_session={token}"))
                        .header("x-csrf-token", csrf.as_str())
                        .body(Body::from("{}"))
                        .unwrap(),
                )
                .await
                .unwrap()
                .status();
            assert!(
                member == StatusCode::UNAUTHORIZED || member == StatusCode::FORBIDDEN,
                "member {method} {path} -> {member}"
            );
        }
    }
}
