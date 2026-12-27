//! Caller-specific public views for one canonical shared conversation.
use crate::{json, shared_chat, App, Result, Value};
use webagent_accounts_host::AccountsStore;
use webagent_models::catalog_switch::{OWNER_TEXT, READER_TEXT};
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
            if meta["not_reviewed"] == true {
                row["not_reviewed"] = json!(true);
            }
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
            if matches!(
                row["message_kind"].as_str(),
                Some("participant_joined" | "participant_left" | "participant_removed")
            ) {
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
/// Who a run belongs to: the person who asked for it, and whose saved credential its waiting call
/// would use, if it uses one.
pub(crate) struct Party {
    requester: String,
    credential: Option<String>,
}
pub(crate) fn party(app: &App, run: &Value) -> Party {
    Party {
        requester: run["requester_user_id"]
            .as_str()
            .unwrap_or(app.store.current_user_id())
            .to_owned(),
        credential: run
            .pointer("/pending/authorization/owner_user_id")
            .and_then(Value::as_str)
            .map(str::to_owned),
    }
}
/// The refusal for anyone but the chat's owner.
pub(crate) const OWNER_DECIDES: &str = "Only the owner of this chat can decide this";
/// Only the chat's owner decides a waiting call, whoever asked for it.
pub(crate) fn may_decide(app: &App) -> bool {
    !observer(app) && shared_chat::actor(app) == app.store.current_user_id()
}
/// [`runs_with`] for rows whose people are not known: each reads its full run.
pub(crate) async fn runs(app: &App, rows: &mut [Value]) -> Result<()> {
    runs_with(app, rows, &[]).await
}
/// What a reader sees of a call waiting for the owner's decision.
fn waiting_call(app: &App, pending: &Value, party: &Party) -> Value {
    let decides = may_decide(app);
    if decides && party.requester == app.store.current_user_id() {
        return pending.clone();
    }
    let theirs = !observer(app) && shared_chat::actor(app) == party.requester;
    // Another person's credential call names its tool only: its input is that person's.
    if !theirs && (!decides || party.credential.is_some()) {
        return json!({"id":pending["id"],"name":pending["name"],"state":pending["state"],
            "authorization_required":true,"can_decide":decides});
    }
    let mut call = pending.clone();
    if let Some(fields) = call.as_object_mut() {
        fields.remove("remember");
    }
    call["can_decide"] = json!(decides);
    call
}
/// Projects public run rows for this caller. `parties[i]` is row i's [`party`] when the
/// caller already holds a record that carries it (a run view written in the run's own
/// transaction); `None`, or no entry, reads the full run as before.
pub(crate) async fn runs_with(
    app: &App,
    rows: &mut [Value],
    parties: &[Option<Party>],
) -> Result<()> {
    // The status list has no chat of its own and shows no figures: they are left out there.
    let held = shared_chat::held(app).await?;
    let actor = shared_chat::actor(app);
    let decides = may_decide(app);
    let mut owner_name: Option<String> = None;
    for (index, row) in rows.iter_mut().enumerate() {
        held.strip_run(row);
        let Some(id) = row["id"].as_str().map(str::to_owned) else {
            continue;
        };
        let read;
        let whose = match parties.get(index).and_then(Option::as_ref) {
            Some(known) => known,
            None => {
                let Some(run) = app.store.get(&format!("run:{id}")).await? else {
                    continue;
                };
                read = party(app, &run);
                &read
            }
        };
        let theirs = !observer(app) && whose.requester == actor;
        // Their own run, or the credential its call uses: also who reads its raw error.
        let own = !observer(app) && whose.credential.as_ref().unwrap_or(&whose.requester) == actor;
        if row["status"] == "waiting_approval" {
            row["can_decide"] = json!(decides);
            row["pending"] = waiting_call(app, &row["pending"], whose);
            // Someone else's request is never kept as a training example.
            if row["pending"]["guard"]["can_save"] == true
                && (whose.requester != app.store.current_user_id() || !may_save_example(app))
            {
                row["pending"]["guard"]["can_save"] = json!(false);
            }
            if !decides {
                if owner_name.is_none() {
                    let owner = app.store.current_user_id();
                    let profile = app.store.user_profile(owner).await?.unwrap_or_default();
                    owner_name = Some(
                        profile["display_name"]
                            .as_str()
                            .filter(|name| !name.trim().is_empty())
                            .unwrap_or("the chat owner")
                            .to_owned(),
                    );
                }
                let name = owner_name.as_deref().unwrap_or_default();
                row["pending"]["waiting_for"] = json!(name);
                row["pending"]["waiting_message"] = json!(format!("Waiting for {name} to decide"));
            }
        } else {
            row["can_decide"] = json!(own);
            if !own {
                row["pending"] = Value::Null;
            }
        }
        if !own {
            // Raw errors may describe private tool inputs.
            row["error"] = Value::Null;
        } else if row["error"] == READER_TEXT {
            // The run keeps the text for the person it answers; its public row has the
            // neutral one, since others in the chat read it too.
            let run = app.store.get(&format!("run:{id}")).await?;
            if run.is_some_and(|run| {
                run["error"] == OWNER_TEXT && run["requester_user_id"] == shared_chat::actor(app)
            }) {
                row["error"] = json!(OWNER_TEXT);
            }
        }
        if !decides && !theirs {
            row["uncertain_calls"] = json!([]);
            row["tool_failure"] = Value::Null;
        }
        if !webagent_app_state::terminal(row["status"].as_str().unwrap_or_default()) {
            row["can_stop"] = json!(decides || theirs);
        }
        if observer(app) {
            row["attachments"] = json!([]);
        }
    }
    Ok(())
}
