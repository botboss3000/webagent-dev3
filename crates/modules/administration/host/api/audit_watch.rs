#![cfg(all(unix, feature = "administrator"))]
//! App-side build-audit bridge: starts the auditor chats the build broker asks for and
//! acknowledges them with the agent's model. The broker records verdicts through the audit
//! tools themselves; this watch only launches sessions.
use crate::tools::administrator::Host;
use crate::{App, State};
use axum::Json;
use serde_json::{json, Value};
use std::time::Duration;
use webagent_administration::dashboard::DASHBOARD_SESSION;

/// Polls the broker for pending auditor launches every 5 seconds until the app stops.
pub(crate) async fn watch(app: App) {
    loop {
        if app.stop.is_cancelled() {
            break;
        }
        if let Err(error) = tick(&app).await {
            tracing::error!(%error, "Build audit watch failed");
        }
        tokio::select! {
            () = app.stop.cancelled() => break,
            () = tokio::time::sleep(Duration::from_secs(5)) => {}
        }
    }
}

/// One poll: reads pending launches as an administrator and starts each one.
async fn tick(app: &App) -> anyhow::Result<()> {
    let admin = crate::api::host_admin::watch_administrator(app).await?;
    let mut caller = app.clone();
    caller.store = app.store.for_user(&admin).await?;
    let page = webagent_administration_host::dashboard::audit(
        &Host(&caller),
        json!({"action": "pending"}),
    )
    .await
    .map_err(|error| anyhow::anyhow!(error.1))?;
    for launch in page["launches"].as_array().cloned().unwrap_or_default() {
        if let Err(error) = start_launch(&caller, &launch).await {
            // The launch stays pending; the next poll retries it (session and message
            // creation are receipt-idempotent, so a retry never starts a second chat).
            tracing::error!(%error, "Build audit launch deferred");
        }
    }
    Ok(())
}

/// Starts one launch's auditor chat (kind `launch`), or resolves the agent's model for a
/// registration, then acknowledges the launch with the broker.
async fn start_launch(app: &App, launch: &Value) -> anyhow::Result<()> {
    let id = launch["id"].as_str().unwrap_or_default().to_owned();
    let kind = launch["kind"].as_str().unwrap_or("launch");
    let role = launch["role"].as_str().unwrap_or("auditor");
    let audit_id = launch["audit_id"].as_str().unwrap_or_default();
    let agent_id = launch["agent_id"].as_str().unwrap_or_default().to_owned();
    let model = app.store.for_agent(&agent_id).await?.agent_model().await?;
    let model_name = model["model"].as_str().unwrap_or_default().to_owned();
    let family = model_family(&model_name);
    let mut session_id = Value::Null;
    if kind == "launch" {
        let created = crate::api::chat_sessions::create_session(
            State(app.clone()),
            Json(json!({
                "client_request_id": format!("audit-launch-{id}"),
                "title": format!("Build audit {role} {audit_id}"),
                "agent_id": agent_id,
            })),
        )
        .await
        .map_err(|error| anyhow::anyhow!(error.1))?;
        let sid = created.0["id"]
            .as_str()
            .ok_or_else(|| anyhow::anyhow!("Auditor session creation returned no id"))?
            .to_owned();
        crate::api::message_admission::send_message(
            app.clone(),
            sid.clone(),
            json!({
                "text": launch["message"].as_str().unwrap_or_default(),
                "client_message_id": format!("audit-message-{id}"),
            }),
        )
        .await
        .map_err(|error| anyhow::anyhow!(error.1))?;
        session_id = json!(sid);
    }
    let request = json!({
        "action": "ack",
        "launch_id": id,
        "session_id": session_id,
        "model": model_name,
        "family": family,
        "agent_id": agent_id,
    });
    let user = app.store.current_user_id();
    let fingerprint = json!(crate::digest(&json!(["v3_build_audit", user])));
    let identity =
        webagent_administration_host::trusted(user, DASHBOARD_SESSION, &fingerprint, true);
    let response = crate::tools::execute_host_trusted(
        "v3_build_audit",
        &request,
        DASHBOARD_SESSION,
        &app.build_socket,
        Some(identity),
        tokio_util::sync::CancellationToken::new(),
    )
    .await?;
    if response["status"] != "success" {
        anyhow::bail!(
            "Broker refused the build audit acknowledgement: {}",
            response["output"].as_str().unwrap_or("unknown refusal")
        );
    }
    Ok(())
}

/// The model family a display model id belongs to: the first word of its short name.
fn model_family(model: &str) -> String {
    let short = model.rsplit('/').next().unwrap_or(model);
    let short = short.split(':').next().unwrap_or(short);
    short
        .split(|c| c == '.' || c == '_' || c == '-')
        .next()
        .unwrap_or(short)
        .to_lowercase()
}

#[cfg(test)]
mod tests {
    use super::model_family;

    #[test]
    fn model_family_uses_the_first_word_of_the_short_model_name() {
        assert_eq!(model_family("openai/gpt-5.1:latest"), "gpt");
        assert_eq!(model_family("anthropic/claude-sonnet-4"), "claude");
        assert_eq!(model_family("deepseek-v3.2"), "deepseek");
        assert_eq!(model_family(""), "");
    }
}
