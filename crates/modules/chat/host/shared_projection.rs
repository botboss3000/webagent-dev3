//! Caller-specific public views for one canonical shared conversation.
use crate::{json, shared_chat, App, Result, Value};
use webagent_accounts_host::AccountsStore;
pub(crate) fn observer(app: &App) -> bool {
    app.chat_access
        .as_ref()
        .is_some_and(|access| matches!(access.kind, shared_chat::AccessKind::Observer))
}
/// Whether this caller may keep what the critical tool guard was shown as a training example:
/// only the chat's owner, signed in, since it holds the chat's messages.
pub(crate) fn may_save_example(app: &App) -> bool {
    shared_chat::actor(app) == app.store.current_user_id()
        && app.identity.as_ref().is_none_or(|caller| {
            caller.kind != webagent_access::identity::CredentialKind::HandoverPage
        })
}
pub(crate) async fn messages(app: &App, rows: &mut [Value]) -> Result<()> {
    for row in rows {
        let rid = row["run_id"].as_str().unwrap_or("");
        let message_id = row["id"].as_str().unwrap_or("");
        let mut metadata = app.store.get(&format!("message_meta:{message_id}")).await?;
        if metadata.is_none() && row["role"] == "user" {
            metadata = app.store.get(&format!("message_meta:{rid}")).await?;
        }
        if let Some(meta) = metadata {
            row["agent_message"] = webagent_chat::messaging::public_binding(&meta["agent_message"]);
            row["author_id"] = meta["author_id"].clone();
            row["author_name"] = meta["author_name"].clone();
            if meta["platform_notice"].is_object() {
                row["platform_notice"] = meta["platform_notice"].clone();
            }
            row["message_kind"] = meta
                .get("message_kind")
                .or_else(|| meta.get("kind"))
                .cloned()
                .unwrap_or(Value::Null);
            // Text a stopped call wrote: "stop" or "undo", for the bubble's label.
            if row["message_kind"] == "after_stop" {
                row["after"] = meta["after"].clone();
            }
            if row["message_kind"] == "participant_joined" {
                row["role"] = json!("system");
            }
            if row["author_name"].is_null() {
                if let Some(author) = row["author_id"].as_str() {
                    let profile = app.store.user_profile(author).await?.unwrap_or(json!({}));
                    row["author_name"] = profile["display_name"].clone();
                }
            }
        } else if row["role"] == "user" {
            row["author_id"] = json!(app.store.current_user_id());
        }
    }
    Ok(())
}
/// The account that may decide a run's pending approval: the credential owner its pending
/// authorization names, else its requester, else the chat's owner.
pub(crate) fn decider(app: &App, run: &Value) -> String {
    run.pointer("/pending/authorization/owner_user_id")
        .and_then(Value::as_str)
        .or_else(|| run["requester_user_id"].as_str())
        .unwrap_or(app.store.current_user_id())
        .to_owned()
}
/// [`runs_with`] for rows whose decider is not known: each reads its full run.
pub(crate) async fn runs(app: &App, rows: &mut [Value]) -> Result<()> {
    runs_with(app, rows, &[]).await
}
/// Projects public run rows for this caller. `deciders[i]` is row i's [`decider`] when the
/// caller already holds a record that carries it (a run view written in the run's own
/// transaction); `None`, or no entry, reads the full run as before.
pub(crate) async fn runs_with(
    app: &App,
    rows: &mut [Value],
    deciders: &[Option<String>],
) -> Result<()> {
    // The status list has no chat of its own and shows no figures: they are left out there.
    let held = shared_chat::held(app).await?;
    for (index, row) in rows.iter_mut().enumerate() {
        held.strip_run(row);
        let Some(id) = row["id"].as_str() else {
            continue;
        };
        let owner = match deciders.get(index).cloned().flatten() {
            Some(owner) => owner,
            None => {
                let Some(run) = app.store.get(&format!("run:{id}")).await? else {
                    continue;
                };
                decider(app, &run)
            }
        };
        let can_decide = !observer(app) && owner == shared_chat::actor(app);
        row["can_decide"] = json!(can_decide);
        if row["pending"]["guard"]["can_save"] == true && !may_save_example(app) {
            row["pending"]["guard"]["can_save"] = json!(false);
        }
        if !can_decide {
            row["pending"] = if row["status"] == "waiting_approval" {
                json!({"state":"waiting","authorization_required":true,"can_decide":false})
            } else {
                Value::Null
            };
            // Raw errors may describe private tool inputs.
            row["error"] = Value::Null;
        }
        if observer(app) {
            row["attachments"] = json!([]);
        }
    }
    Ok(())
}
