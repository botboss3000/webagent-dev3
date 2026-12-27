//! The chat's task panel API: the session task list with its newest revisions, and the
//! user's edits, which the agent receives with its next model call. The session router has
//! already scoped `app` to the session and checked that the caller may view it (read) or
//! send in it (edits).
use super::*;
use webagent_chat::task_list::{self as rules, List};
use webagent_chat_host_storage::{ArtifactStore, TaskListStore};

fn invalid(error: impl std::fmt::Display) -> ApiError {
    ApiError(StatusCode::BAD_REQUEST, error.to_string())
}

/// The user requests the panel shows: each label with its first words and time.
pub(crate) fn request_view(requests: &rules::Requests) -> Value {
    json!(requests
        .items
        .iter()
        .map(|item| json!({"id":item.id,"text":item.text,"at":item.at}))
        .collect::<Vec<_>>())
}

/// The session's task list (`null` before the first write), its revision, the counted user
/// requests and the newest revisions with their changes.
pub(crate) async fn read(app: &App, sid: &str) -> Api {
    let document = app.store.task_list_current(sid).await?;
    let history = app.store.task_list_history(sid).await?;
    let requests = app.store.task_requests(sid).await?;
    Ok(Json(json!({
        "revision":document.as_ref().and_then(|d| d["revision"].as_u64()).unwrap_or(0),
        "list":document.map(|d| d["list"].clone()),
        "requests":request_view(&requests),
        "history":history,
    })))
}

/// The user's edit of one section and its steps, in `task_list_write`'s form, or `restore`
/// to bring set-aside requests back, fenced to `expected_revision` and retried safely
/// under `request_id`.
pub(crate) async fn write(app: &App, sid: &str, body: &Value) -> Api {
    let request = required(body, "request_id", 64)?;
    let expected = body["expected_revision"]
        .as_u64()
        .ok_or_else(|| invalid("expected_revision is required"))?;
    let mut form = json!({
        "steps":body.get("steps").cloned().unwrap_or_else(|| json!([])),
        "restore":body.get("restore").cloned().unwrap_or_else(|| json!([])),
    });
    if !body["section"].is_null() {
        form["section"] = body["section"].clone();
    }
    let write: rules::Write = serde_json::from_value(form).map_err(invalid)?;
    let list: List = match app.store.task_list_current(sid).await? {
        Some(document) => serde_json::from_value(document["list"].clone()).map_err(invalid)?,
        None => List::default(),
    };
    if list.revision != expected {
        return Err(conflict(&format!(
            "The task list is at revision {}; reload it",
            list.revision
        )));
    }
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_millis() as u64);
    let target = write.section.id.clone();
    let words = new_words(&list, &write);
    let (next, changes) = rules::apply(&list, write, now).map_err(invalid)?;
    crate::manager::admit_text(app, sid, &words).await?;
    let mut saved = app
        .store
        .task_list_user_write(
            sid,
            request,
            expected,
            &json!(next),
            &json!(changes),
            &rules::marks(&list, &next),
        )
        .await
        .map_err(|error| conflict(&error.to_string()))?;
    // A plan's section keeps the plan's checklist current for the user's edits too.
    let section = match target {
        Some(id) => rules::section(&next, &id),
        None => next.sections.last(),
    };
    if let Some(section) = section.filter(|section| section.plan) {
        saved["plan"] = json!(match plan_update(app, sid, request, section).await {
            Ok(()) => "The plan's checklist was updated.".to_owned(),
            Err(error) => format!("The plan's checklist was not updated: {error}"),
        });
    }
    Ok(Json(saved))
}

/// The words `write` brings to the agent: its texts that are not in the list yet, one per line. A
/// tick, a restored request or a text sent back unchanged brings none.
fn new_words(list: &List, write: &rules::Write) -> String {
    fn collect(value: &Value, known: &mut std::collections::HashSet<String>) {
        match value {
            Value::String(text) => {
                known.insert(text.clone());
            }
            Value::Array(items) => items.iter().for_each(|item| collect(item, known)),
            Value::Object(fields) => fields.values().for_each(|field| collect(field, known)),
            _ => {}
        }
    }
    let mut known = std::collections::HashSet::new();
    collect(&json!(list), &mut known);
    let section = &write.section;
    let mut texts = vec![&section.title, &section.notes, &section.summary];
    for step in &write.steps {
        texts.extend([&step.label, &step.outcome]);
    }
    let evidence = write.steps.iter().flat_map(|step| &step.evidence).flatten();
    texts
        .into_iter()
        .flatten()
        .chain(evidence)
        .map(|text| text.trim())
        .filter(|text| !text.is_empty() && !known.contains(*text))
        .collect::<Vec<_>>()
        .join("\n")
}

/// Rewrite the checklist of the plan that seeded `section` from its steps for the user's
/// `request`.
async fn plan_update(app: &App, sid: &str, request: &str, section: &rules::Section) -> Result<()> {
    let id = rules::plan_artifact_id(section);
    let plan = app
        .store
        .session_artifacts(sid)
        .await?
        .into_iter()
        .find(|artifact| artifact["id"] == id)
        .ok_or_else(|| anyhow::anyhow!("The session has no plan {id}"))?;
    let body = rules::plan_with_checklist(&plan, section)?;
    app.store
        .session_artifact_user_write(sid, request, "plan", id, &body)
        .await?;
    Ok(())
}
