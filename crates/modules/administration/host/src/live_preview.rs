//! Live preview calls to the build broker (docs/live-preview.md).
use crate::{trusted, AdministrationHost};
use axum::http::StatusCode;
use serde_json::{json, Value};
use tokio_util::sync::CancellationToken;
use webagent_administration::dashboard::DASHBOARD_SESSION;
use webagent_host_core::{digest, ApiError, BrokerUnreachable};

const NAME: &str = "v3_build_preview";

async fn call(
    host: &dyn AdministrationHost,
    user: &str,
    sid: &str,
    administrator: bool,
    arguments: Value,
) -> anyhow::Result<Result<Value, String>> {
    let fingerprint = json!(digest(&json!([NAME, user])));
    let identity = trusted(user, sid, &fingerprint, administrator);
    let mut reply = host
        .broker(
            NAME,
            &arguments,
            sid,
            Some(identity),
            CancellationToken::new(),
        )
        .await?;
    Ok(if reply["status"] == "success" {
        Ok(reply["output"].take())
    } else {
        Err(reply["output"]
            .as_str()
            .unwrap_or("The build broker refused the live preview request")
            .to_owned())
    })
}

/// A request of the signed-in administrator whose store `host` holds; the routes admit nobody else.
pub async fn own(host: &dyn AdministrationHost, arguments: Value) -> Result<Value, ApiError> {
    let user = host.store().current_user_id();
    match call(host, user, DASHBOARD_SESSION, true, arguments).await {
        Ok(Ok(value)) => Ok(value),
        Ok(Err(why)) => Err(ApiError(StatusCode::CONFLICT, why)),
        Err(error) if error.downcast_ref::<BrokerUnreachable>().is_some() => Err(ApiError(
            StatusCode::SERVICE_UNAVAILABLE,
            "The build broker does not answer; try again in a moment".into(),
        )),
        Err(error) => Err(error.into()),
    }
}

/// A request of the run in chat `sid`, under the rights of the person it acts for; `Err` is the
/// broker's refusal in words.
pub async fn ask(
    host: &dyn AdministrationHost,
    sid: &str,
    arguments: Value,
) -> anyhow::Result<Result<Value, String>> {
    let administrator = host.administrator(sid).await?;
    call(host, host.actor(), sid, administrator, arguments).await
}
