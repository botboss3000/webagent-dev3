#![cfg(feature = "administrator")]
//! "Run the auditor again" on a chat's Broker card: whether a task's audit waits because its
//! auditor gave no verdict, and the request that starts that auditor once more. The broker
//! decides both; it refuses another person's task, an audit with a verdict and a third time.
use crate::App;
use serde_json::{json, Value};
use std::time::Duration;
use tokio_util::sync::CancellationToken;

/// How the broker's question about an auditor without a verdict begins (`NO_VERDICT_QUESTIONS`
/// in `build-service/audit.py`).
const NO_VERDICT: &[&str] = &[
    "The auditor could not run (",
    "The auditor did not reply in time",
];

/// The states of an audit whose auditor runs (`reopen_unanswered` in the same file).
const RUNS: &[&str] = &["building", "postbuilding", "second_review"];

/// How long a card read waits for the broker before it leaves the button out.
const READ_WAIT: Duration = Duration::from_secs(3);

/// The open audit cards among a chat's components that ask about an auditor without a verdict,
/// as (card, audit) ids.
fn unanswered(components: &[Value]) -> Vec<(String, String)> {
    components
        .iter()
        .map(|row| &row["component"])
        .filter(|card| card["type"] == "audit_card" && !card["lifecycle"]["user_state"].is_string())
        .filter(|card| {
            card["data"]["prompt"]
                .as_str()
                .is_some_and(|text| NO_VERDICT.iter().any(|start| text.starts_with(start)))
        })
        .filter_map(|card| {
            Some((
                card["id"].as_str()?.to_owned(),
                card["data"]["audit_id"].as_str()?.to_owned(),
            ))
        })
        .collect()
}

async fn broker(app: &App, sid: &str, arguments: Value, trusted: Value) -> anyhow::Result<Value> {
    crate::tools::execute_host_trusted(
        "v3_build_audit",
        &arguments,
        sid,
        &app.build_socket,
        Some(trusted),
        CancellationToken::new(),
    )
    .await
}

/// The chat's open questions about an auditor without a verdict; a failed read finds none.
async fn questions(app: &App, sid: &str) -> Vec<(String, String)> {
    let components = app.store.base_chat_components(sid).await;
    unanswered(&components.unwrap_or_default())
}

/// The questions among `cards` that belong to the audit in a broker's snapshot reply, and
/// that audit's state; None when the broker gave no snapshot.
fn of_audit(cards: Vec<(String, String)>, reply: &Value) -> Option<(Vec<String>, String)> {
    let audit = &reply["output"];
    if reply["status"] != "success" {
        return None;
    }
    let state = audit["state"].as_str()?.to_owned();
    let own = cards
        .into_iter()
        .filter(|(_, audit_id)| audit["id"] == audit_id.as_str())
        .map(|(card, _)| card)
        .collect();
    Some((own, state))
}

fn snapshot(task_id: &str) -> Value {
    json!({"action": "snapshot", "task_id": task_id})
}

/// Whether `task_id`'s audit waits because its auditor gave no verdict. A chat without such an
/// open question never asks the broker, and a broker that is slow or restarting offers nothing.
pub(crate) async fn waiting(app: &App, sid: &str, task_id: &str, trusted: Value) -> bool {
    let cards = questions(app, sid).await;
    if cards.is_empty() {
        return false;
    }
    let read = broker(app, sid, snapshot(task_id), trusted);
    let Ok(Ok(reply)) = tokio::time::timeout(READ_WAIT, read).await else {
        return false;
    };
    of_audit(cards, &reply).is_some_and(|(own, state)| state == "awaiting_user" && !own.is_empty())
}

/// Asks the broker to run the task's auditor again and returns its reply. When the
/// auditor runs, its question is closed in the chat too, also after a refusal or a lost reply
/// (the broker had already agreed); the builder's agent reads why.
pub(crate) async fn rerun(
    app: &App,
    sid: &str,
    task_id: &str,
    trusted: Value,
) -> anyhow::Result<Value> {
    let request = json!({"action": "rerun", "task_id": task_id});
    let reply = broker(app, sid, request, trusted.clone()).await;
    let cards = questions(app, sid).await;
    if cards.is_empty() {
        return reply;
    }
    let after = broker(app, sid, snapshot(task_id), trusted).await;
    let Some((own, state)) = after.ok().and_then(|after| of_audit(cards, &after)) else {
        return reply;
    };
    if !RUNS.contains(&state.as_str()) {
        return reply;
    }
    let answer = json!({"text": "The auditor runs again."});
    let note = "[The build auditor gave no verdict and was started again. Nothing is held for an answer to that question now.]";
    for card in &own {
        if let Err(error) = app
            .store
            .base_component_settle(sid, card, &answer, note)
            .await
        {
            tracing::warn!(cause = %error, "Audit card not closed after its auditor was started again");
        }
    }
    if reply.is_err() && !own.is_empty() {
        return Ok(json!({"status": "success", "output": {"task_id": task_id}}));
    }
    reply
}

#[cfg(test)]
mod tests {
    use super::*;

    fn card(id: &str, prompt: &str, state: Value) -> Value {
        json!({"component": {"id": id, "type": "audit_card", "lifecycle": {"user_state": state},
            "data": {"audit_id": "audit-1", "prompt": prompt}}})
    }

    #[test]
    fn only_an_open_question_about_a_missing_verdict_counts() {
        let rows = [
            card(
                "late",
                "The auditor did not reply in time, so nobody",
                Value::Null,
            ),
            card(
                "broken",
                "The auditor could not run (model gone), so",
                Value::Null,
            ),
            card("own", "Did you mean the phone layout?", Value::Null),
            card(
                "done",
                "The auditor did not reply in time, so nobody",
                json!("answered"),
            ),
            json!({"component": {"id": "choice", "type": "choice", "lifecycle": {}}}),
        ];
        let found: Vec<String> = unanswered(&rows).into_iter().map(|(id, _)| id).collect();
        assert_eq!(found, ["late", "broken"]);
    }

    #[test]
    fn a_question_is_judged_by_its_own_audits_state() {
        let cards = || vec![("late".to_owned(), "audit-1".to_owned())];
        let reply = |id: &str, state: &str| json!({"status": "success", "output": {"id": id, "state": state}});
        for state in ["awaiting_user", "building"] {
            assert_eq!(
                of_audit(cards(), &reply("audit-1", state)),
                Some((vec!["late".to_owned()], state.to_owned()))
            );
        }
        assert_eq!(
            of_audit(cards(), &reply("audit-2", "building")),
            Some((vec![], "building".to_owned()))
        );
        let refused = json!({"status": "error", "output": "not yours"});
        assert_eq!(of_audit(cards(), &refused), None);
    }
}
