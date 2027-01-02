#![cfg(all(unix, feature = "administrator"))]
//! Admin > Performance tracker (docs/build-audit.md, "Performance tracker"): the build broker's
//! deterministic builder and auditor metrics for a window of days, each builder chat's agent
//! and model, and a written summary by an auditor agent. Every number comes from the broker's
//! audit store; the summary chat only words them.
use super::*;
use crate::model_selection::ModelSelectionStoreExt;
use crate::tools::administrator::Host;
use webagent_administration_host::dashboard;

/// The windows the broker counts over, in days.
const WINDOWS: [u64; 4] = [7, 30, 90, 365];
/// Recent audits sent to the summary chat; the page shows the full list.
const SUMMARY_AUDITS: usize = 20;

/// The tracker routes; the caller adds administrator authentication and CSRF.
pub(super) fn admin_router() -> Router<App> {
    Router::new()
        .route("/admin/performance", get(read))
        .route("/admin/performance/summary", post(summarize))
}

#[derive(serde::Deserialize)]
pub(crate) struct Window {
    window_days: Option<u64>,
}

fn window(days: Option<u64>) -> Result<u64, ApiError> {
    let days = days.unwrap_or(30);
    if WINDOWS.contains(&days) {
        Ok(days)
    } else {
        Err(ApiError(
            StatusCode::BAD_REQUEST,
            "window_days must be 7, 30, 90 or 365".into(),
        ))
    }
}

/// The broker's metrics with each builder row's agent and model added. A chat the signed-in
/// administrator cannot read (deleted, or another account's) keeps null agent and model.
async fn metrics(app: &App, days: u64) -> Result<Value, ApiError> {
    let mut snapshot = dashboard::audit(
        &Host(app),
        json!({"action": "metrics", "window_days": days}),
    )
    .await?;
    if let Some(rows) = snapshot["builders"].as_array_mut() {
        for row in rows.iter_mut() {
            let Some(sid) = row["session_id"].as_str().map(str::to_owned) else {
                continue;
            };
            let Ok(agent) = crate::session_agent_id(app, &sid).await else {
                continue;
            };
            let model = builder_model(app, &agent, &sid).await.ok();
            row["agent_id"] = json!(agent);
            row["model"] = json!(model);
        }
    }
    Ok(snapshot)
}

/// The model a builder chat runs on: its own model choice when it made one (the chat's model
/// picker), else its agent's model for the chat's mode.
async fn builder_model(app: &App, agent: &str, sid: &str) -> anyhow::Result<String> {
    let chosen = app
        .store
        .get(&format!("session_chat_controls:{sid}"))
        .await?
        .and_then(|saved| saved["entry_id"].as_str().map(str::to_owned));
    let Some(entry) = chosen else {
        return super::audit_watch::auditor_model(app, agent, Some(sid)).await;
    };
    let plan = app
        .store
        .agent_model_catalog(agent)
        .await?
        .resolve_custom(agent, &entry)?;
    plan.candidates
        .first()
        .map(|candidate| candidate.upstream_model.clone())
        .ok_or_else(|| anyhow::anyhow!("The chat's model has no usable candidate"))
}

pub(crate) async fn read(State(app): State<App>, Query(query): Query<Window>) -> Api {
    let days = window(query.window_days)?;
    let mut snapshot = metrics(&app, days).await?;
    // Scout (docs/scout.md, "Measurements"): counted by the engine, not the broker.
    let pool = webagent_engine::runtime::models::ModelRecords::application_pool((&app.store));
    snapshot["scout"] = webagent_engine::scout_stats::summary(pool, days as i64)
        .await
        .map_err(|error| ApiError(StatusCode::INTERNAL_SERVER_ERROR, error.to_string()))?;
    // Auto-plus (docs/auto-plus.md, "Measurement"): would-be moves, counted by the engine.
    snapshot["auto_plus"] = webagent_engine::auto_plus_stats::summary(pool, days as i64)
        .await
        .map_err(|error| ApiError(StatusCode::INTERNAL_SERVER_ERROR, error.to_string()))?;
    Ok(Json(snapshot))
}

/// The agent that writes the summary: an auditor the broker names, else the report-only one, which only the setting names.
fn summary_agent(agents: &Value, setting: &Value) -> Option<String> {
    ["prebuild"]
        .iter()
        .map(|role| &agents[*role])
        .chain([&setting["report"]])
        .find_map(|id| id.as_str().filter(|id| !id.is_empty()))
        .map(str::to_owned)
}

/// Starts (or, for unchanged numbers, reuses) a chat in which an auditor agent writes the
/// summary of one metrics snapshot, and records it with the broker for the page to show.
pub(crate) async fn summarize(State(app): State<App>, Json(query): Json<Window>) -> Api {
    let days = window(query.window_days)?;
    let mut snapshot = metrics(&app, days).await?;
    let agents = snapshot["auditor_agents"].clone();
    // The broker never names the report-only auditor, so the setting is read here. An unreadable file must not stop
    // a summary when the broker named an agent.
    let setting = webagent_configuration::live::json(
        "config/system/build-audit.json",
        64 * 1024,
        webagent_configuration::build_audit::validate,
    )
    .unwrap_or_default();
    let agent = summary_agent(&agents, &setting).ok_or_else(|| {
        ApiError(
            StatusCode::CONFLICT,
            "Assign an auditor agent on the Builds page first".into(),
        )
    })?;
    let digest = snapshot["digest"].as_str().unwrap_or_default().to_owned();
    if digest.len() != 64 {
        return Err(ApiError(
            StatusCode::BAD_GATEWAY,
            "The broker returned metrics without a digest".into(),
        ));
    }
    if let Some(audits) = snapshot["audits"].as_array_mut() {
        audits.truncate(SUMMARY_AUDITS);
    }
    only_digested(&mut snapshot);
    let text = summary_request(days, &snapshot);
    let key = summary_key(&agent, &text);
    let created = crate::api::chat_sessions::create_session(
        State(app.clone()),
        Json(json!({
            "client_request_id": format!("tracker-summary-{days}-{key}"),
            "title": format!("Performance summary, last {days} days"),
            "agent_id": agent,
        })),
    )
    .await?;
    let sid = created.0["id"]
        .as_str()
        .ok_or_else(|| {
            ApiError(
                StatusCode::BAD_GATEWAY,
                "Summary chat creation returned no id".into(),
            )
        })?
        .to_owned();
    let (_status, _reply) = crate::api::message_admission::send_app_message(
        app.clone(),
        sid.clone(),
        json!({
            "text": text,
            "client_message_id": format!("tracker-summary-message-{key}"),
        }),
    )
    .await?;
    let recorded = dashboard::audit(
        &Host(&app),
        json!({"action": "summary_record", "session_id": sid, "agent_id": agent,
               "window_days": days, "metrics_digest": digest}),
    )
    .await?;
    Ok(Json(
        json!({"session_id": sid, "summary": recorded["summary"]}),
    ))
}

/// Names the summary's chat and message: the same agent and text reuse them, anything else starts
/// a new chat instead of being refused as a changed repeat (#1014).
fn summary_key(agent: &str, text: &str) -> String {
    crate::digest(&json!(["tracker-summary", agent, text]))[..24].to_owned()
}

/// Leaves out what the digest does not cover. `report_only`: a reused summary chat would quote old
/// numbers. `generated_at`: the same numbers must give the same message, or the chat refuses it.
fn only_digested(snapshot: &mut Value) {
    if let Some(object) = snapshot.as_object_mut() {
        for key in ["summary", "auditor_agents", "report_only", "generated_at"] {
            object.remove(key);
        }
    }
}

/// The summary chat's one message: what to write, and the numbers it may use.
fn summary_request(days: u64, snapshot: &Value) -> String {
    format!(
        "Write a short performance summary of the build audit pipeline for the last {days} \
         days, for the app's administrator. Use only the numbers in the JSON below; do not \
         call tools or read files, and do not record a verdict. Plain words, no jargon. \
         Sections: Overall (audits, outcomes, open cards); Builders (per agent and model: \
         problems found, fix rounds, tests missing, how many they fixed); Auditors (per role \
         and model: verdicts, timeouts, time to verdict, criteria a later stage found it \
         missed); Tests (how often coverage was adequate, weak or missing); Problems (fixable \
         by better guidance or tools, versus model limitation, versus auditor false positive, \
         and the areas they cluster in); What to change next (at most three concrete \
         suggestions, each tied to a number). Say when there is too little data to judge.\n\n\
         ```json\n{}\n```",
        serde_json::to_string_pretty(snapshot).unwrap_or_default()
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn another_agent_or_text_starts_another_summary_chat() {
        let key = summary_key("auditor", "numbers");
        assert_eq!(key.len(), 24);
        assert_eq!(key, summary_key("auditor", "numbers"));
        assert_ne!(key, summary_key("other", "numbers"));
        assert_ne!(key, summary_key("auditor", "new numbers"));
    }

    #[test]
    fn only_the_broker_windows_are_accepted() {
        assert_eq!(window(None).unwrap(), 30);
        assert_eq!(window(Some(7)).unwrap(), 7);
        assert!(window(Some(3)).is_err());
    }

    #[test]
    fn the_summary_writer_falls_back_to_the_report_only_auditor() {
        let none = json!({"second": null, "postbuild": null, "prebuild": null});
        assert_eq!(
            summary_agent(&none, &json!({"report": "agent-r"})).as_deref(),
            Some("agent-r")
        );
        assert_eq!(
            summary_agent(
                &json!({"prebuild": "agent-p"}),
                &json!({"report": "agent-r"})
            )
            .as_deref(),
            Some("agent-p")
        );
        assert_eq!(summary_agent(&none, &Value::Null), None);
        // The retired post-build roles no longer write it.
        let retired = json!({"second": "agent-s", "postbuild": "agent-q"});
        assert_eq!(summary_agent(&retired, &Value::Null), None);
    }

    #[test]
    fn the_summary_request_carries_the_numbers_and_forbids_tools() {
        let text = summary_request(7, &json!({"totals": {"audits": 3}}));
        assert!(text.contains("last 7 days"));
        assert!(text.contains("\"audits\": 3"));
        assert!(text.contains("do not call tools"));
    }

    #[test]
    fn unchanged_numbers_give_the_same_summary_request() {
        let request = |at: u64| {
            let mut snapshot = json!({"totals": {"audits": 3}, "generated_at": at});
            only_digested(&mut snapshot);
            summary_request(7, &snapshot)
        };
        assert_eq!(request(1), request(2));
    }
}
