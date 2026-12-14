//! The Issues tracker admin page's routes (docs/issue-reporting.md): every entry, one entry
//! with its occurrences and comments, and `issue_manage` actions. Administrators only.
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

pub(crate) fn router() -> Router<App> {
    Router::new()
        .route("/", get(list))
        .route("/manage", post(manage))
        .route("/{id}", get(entry))
}
