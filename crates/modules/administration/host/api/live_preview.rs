#![cfg(all(unix, feature = "administrator"))]
//! Live preview (docs/live-preview.md): each administrator's switch and choices, the page's bar,
//! and a browser's view of one task. The build broker keeps the choices and makes the copies; the
//! router adds administrator authentication and CSRF, and the broker checks the administrator again.
use super::*;
use crate::tools::administrator::Host;
use axum::{http::HeaderMap, http::StatusCode, Extension};
use serde_json::{json, Value};
use webagent_administration::live_preview::Request;
use webagent_administration_host::live_preview;
use webagent_webapp::live_preview::session_mark;

/// The live preview routes; the caller adds administrator authentication and CSRF.
pub(super) fn admin_router() -> Router<App> {
    Router::new()
        .route("/admin/live-preview", get(view).post(change))
        .route("/admin/live-preview/bar", get(bar))
}

/// The caller's switch, tasks, groups and copy state, for the Builds page.
pub(crate) async fn view(Extension(app): Extension<App>) -> Api {
    let host = Host(&app);
    Ok(Json(
        live_preview::own(&host, json!({"action":"view"})).await?,
    ))
}

/// One change: the switch, a task left out or in, a pick, or this browser's view of one task.
pub(crate) async fn change(
    Extension(app): Extension<App>,
    headers: HeaderMap,
    Json(request): Json<Request>,
) -> Api {
    let mark = session_mark(webagent_accounts::session_token(&headers));
    let host = Host(&app);
    Ok(Json(
        live_preview::own(&host, request.arguments(&mark)).await?,
    ))
}

/// What the page's bar shows this browser. Read from the broker's state file, so a page that
/// looks every few seconds asks the broker nothing and does not keep it awake.
pub(crate) async fn bar(State(app): State<App>, headers: HeaderMap) -> Api {
    let asleep = webagent_administration::broker_sleep::asleep(&app.build_socket);
    Ok(Json(match crate::ui_pages::preview(&app, &headers).await {
        Some(preview) => preview.bar(asleep),
        None => json!({"on":false}),
    }))
}

/// The task view of chat `sid`'s signed-in browser: `{run_id, mark, task_id}`.
fn view_key(sid: &str) -> String {
    format!("administrator_browser:preview_task:{sid}")
}

/// Which task's own view the agent's browser, signed in with `token`, shows after this call.
/// `preview_task` on a navigate opens one; it lasts for the run, until another sign-in, or until a
/// navigate with an empty `preview_task`. The broker allows only a task of this chat, and only for
/// an administrator. `Err` holds the reason for the agent.
pub(crate) async fn agent_view(
    app: &App,
    sid: &str,
    run_id: &str,
    token: Option<&str>,
    args: &Value,
) -> anyhow::Result<Result<Option<String>, String>> {
    let asked = args["preview_task"].as_str();
    let kept = app.store.get(&view_key(sid)).await?;
    let Some(token) = token else {
        return Ok(match asked {
            Some(task) if !task.is_empty() => Err(NOT_SIGNED_IN.into()),
            _ => Ok(None),
        });
    };
    let mark = session_mark(token);
    let host = Host(app);
    if let Some(task) = asked.filter(|task| !task.is_empty()) {
        let open = json!({"action":"open","task_id":task,"session":mark});
        return Ok(match live_preview::ask(&host, sid, open).await? {
            Ok(_) => {
                let record = json!({"run_id":run_id,"mark":mark,"task_id":task});
                app.store.put(&view_key(sid), &record).await?;
                Ok(Some(task.to_owned()))
            }
            Err(why) => Err(why),
        });
    }
    let Some(kept) = kept else {
        return Ok(Ok(None));
    };
    if asked.is_none() && kept["run_id"] == run_id && kept["mark"] == mark.as_str() {
        return Ok(Ok(kept["task_id"].as_str().map(str::to_owned)));
    }
    if let Some(old) = kept["mark"].as_str() {
        let close = json!({"action":"close","session":old});
        // A refusal means the chat's person is no administrator any more, whom the app shows only
        // the release. The view of an earlier sign-in is nobody's and ends by itself.
        let closed = live_preview::ask(&host, sid, close).await;
        if old == mark {
            let _refused_or_closed = closed?;
        }
    }
    app.store.delete(&view_key(sid)).await?;
    Ok(Ok(None))
}

/// The files that the draft check of chat `sid` shows as released, with the way on, if any.
pub(crate) async fn left_out(app: &App, sid: &str) -> anyhow::Result<Option<Value>> {
    let kept = app.store.get(&view_key(sid)).await?;
    let mark = kept.as_ref().and_then(|kept| kept["mark"].as_str());
    Ok(mark.and_then(webagent_webapp::live_preview::left_out))
}

const NOT_SIGNED_IN: &str = "preview_task needs this app opened signed in: navigate to one of its \
    allowed pages (browser_read allowed_sites lists them) without signed_in false";

#[cfg(test)]
mod tests {
    use axum::{
        body::Body,
        http::{Request, StatusCode},
    };
    use tower::ServiceExt;

    #[tokio::test]
    async fn live_preview_routes_refuse_anonymous_callers() {
        let (_root, app) = crate::runtime_tests::fixture().await;
        let router = crate::router(app);
        for (method, path) in [
            ("GET", "/api/v3/admin/live-preview"),
            ("POST", "/api/v3/admin/live-preview"),
            ("GET", "/api/v3/admin/live-preview/bar"),
        ] {
            let request = Request::builder()
                .method(method)
                .uri(path)
                .header("content-type", "application/json")
                .body(Body::from("{}"))
                .unwrap();
            let status = router.clone().oneshot(request).await.unwrap().status();
            assert!(
                matches!(status, StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN),
                "{method} {path} -> {status}"
            );
        }
    }
}
