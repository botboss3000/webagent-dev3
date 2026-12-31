#![cfg(all(unix, feature = "administrator"))]
//! One build's audits on its card (docs/build-audit/per-build.md): the switches for this build, every audit of its
//! release with the auditor's last message and each fault's issue, and the brief for an auditor outside the app. The
//! broker owns the audits; only administrators reach these routes (the router adds administrator auth and CSRF, and
//! the broker checks administrator again).
use super::*;
use crate::tools::administrator::Host;
use serde_json::{json, Value};
use webagent_administration::dashboard::AuditSwitchRequest;
use webagent_administration_host::dashboard;

/// The most characters of an auditor's last message a card shows; its chat has the rest.
const SAID: usize = 1200;

pub(super) fn admin_router() -> Router<App> {
    Router::new()
        .route("/admin/builds/{job_id}/audits", get(card))
        .route("/admin/builds/{job_id}/audit-switch", post(switch))
        .route("/admin/builds/{job_id}/audit-handover", post(handover))
}

async fn card(State(app): State<App>, Path(job_id): Path<String>) -> Api {
    let mut answer = dashboard::audit_card(&Host(&app), &job_id).await?;
    let issues = webagent_issue_reporting::Issues::open(&app.store.root)
        .await
        .ok();
    for audit in answer["audits"].as_array_mut().into_iter().flatten() {
        for session in audit["sessions"].as_array_mut().into_iter().flatten() {
            // A chat that is gone or another administrator's has no last message here; its link still stands.
            let sid = session["session_id"].as_str().unwrap_or_default();
            if let Ok((rows, _)) = app.store.chat_snapshot(sid).await {
                session["said"] = json!(last_answer(&rows));
            }
        }
        for fault in audit["faults"].as_array_mut().into_iter().flatten() {
            let Some((store, entry)) = issues.as_ref().zip(fault["issue"].as_i64()) else {
                continue;
            };
            if let Ok(Some(found)) = store.get(entry).await {
                fault["issue_status"] = found["entry"]["status"].clone();
            }
        }
    }
    Ok(Json(answer))
}

/// The last thing an auditor wrote in its chat, cut to what a card shows; empty before its first answer.
fn last_answer(rows: &[Value]) -> String {
    let text = rows
        .iter()
        .rev()
        .filter(|row| row["role"] == "assistant")
        .filter_map(|row| row["content"].as_str())
        .map(str::trim)
        .find(|text| !text.is_empty())
        .unwrap_or_default();
    let mut said: String = text.chars().take(SAID).collect();
    if said.len() < text.len() {
        said.push('…');
    }
    said
}

async fn switch(
    State(app): State<App>,
    Path(job_id): Path<String>,
    Json(request): Json<AuditSwitchRequest>,
) -> Api {
    Ok(Json(
        dashboard::audit_switch(&Host(&app), &job_id, &request).await?,
    ))
}

async fn handover(State(app): State<App>, Path(job_id): Path<String>) -> Api {
    let given = dashboard::audit_handover(&Host(&app), &job_id).await?;
    let agent = given["agent_id"].as_str().unwrap_or_default();
    // The auditor's own guidance as an administrator last saved it; the shipped text when it has none.
    let live = match crate::agents_api::modes_config(&app.store, agent).await {
        Ok(config) => webagent_agents::modes::resolve(&config, "postbuild")
            .ok()
            .and_then(|mode| mode["prompt"].as_str().map(str::to_owned)),
        Err(error) => {
            tracing::warn!(%error, "Auditor guidance not read; the handover uses the shipped text");
            None
        }
    };
    let guidance = live
        .filter(|text| !text.trim().is_empty())
        .unwrap_or_else(|| webagent_agents::build_agents::postbuild_guidance().to_owned());
    Ok(Json(json!({
        "job_id": given["job_id"], "audit_id": given["audit_id"],
        "brief": brief(&guidance, &given),
    })))
}

/// The whole brief, in the order an auditor of the app gets it: its guidance, then its starting message, then how to
/// do both from outside the app.
fn brief(guidance: &str, given: &Value) -> String {
    let part = |key: &str| given[key].as_str().unwrap_or_default().trim().to_owned();
    format!(
        "# Your guidance\n\n{}\n\n# The audit to do\n\n{}\n\n{}\n",
        guidance.trim(),
        part("message"),
        part("guide")
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_brief_has_the_guidance_first_then_the_message_then_the_outside_part() {
        let text = brief(
            "Judge it.",
            &json!({"message": "Audit abc.", "guide": "## You do this audit from outside the app"}),
        );
        let at = |part: &str| text.find(part).unwrap();
        assert!(at("Judge it.") < at("Audit abc."));
        assert!(at("Audit abc.") < at("## You do this audit from outside"));
        assert!(webagent_agents::build_agents::postbuild_guidance().contains("Build Auditor"));
    }

    #[test]
    fn the_last_answer_is_the_newest_written_one_and_is_cut() {
        let rows = [
            json!({"role": "assistant", "content": "First"}),
            json!({"role": "user", "content": "Go on"}),
            json!({"role": "assistant", "content": "é".repeat(SAID + 5)}),
            json!({"role": "assistant", "content": " "}),
            json!({"role": "user", "content": "Later"}),
        ];
        assert_eq!(last_answer(&rows), "é".repeat(SAID) + "…");
        assert_eq!(last_answer(&rows[..2]), "First");
        assert_eq!(last_answer(&[]), "");
    }
}
