//! Caller-specific public views for one canonical shared conversation.
use crate::{json, shared_chat, App, Result, Value};
use webagent_access::chat_people;
use webagent_accounts_host::AccountsStore;
use webagent_engine::balance_wait;
use webagent_models::catalog_switch::{self, CatalogReason, Stage, OWNER_TEXT, READER_TEXT};
/// Whether this caller may keep what the critical tool guard was shown as a training example:
/// only the chat's owner, signed in, since it holds the chat's messages.
pub(crate) fn may_save_example(app: &App) -> bool {
    shared_chat::actor(app) == app.store.current_user_id()
        && app.identity.as_ref().is_none_or(|caller| {
            caller.kind != webagent_access::identity::CredentialKind::HandoverPage
        })
}
pub(crate) async fn messages(app: &App, rows: &mut [Value]) -> Result<()> {
    let owner = app.store.current_user_id();
    // Read once, and only for a chat somebody joined, staff included.
    let mut others = app
        .chat_access
        .as_ref()
        .is_some_and(|access| !access.is_owner());
    for row in rows.iter_mut() {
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
            others |= row["author_id"].as_str().is_some_and(|id| id != owner);
            // Taken back before the agent read it.
            if meta["withdrawn"].is_object() {
                row["withdrawn"] = json!(true);
            }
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
                Some(
                    "participant_joined"
                        | "participant_left"
                        | "participant_removed"
                        | "help_closed"
                )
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
            row["author_id"] = json!(owner);
        }
    }
    if others {
        people_in_rows(app, rows).await?;
    }
    Ok(())
}
/// In a chat with others: marks what guests and staff wrote, also after they left, and names the owner on their messages from
/// before anybody else came in, which carry no name.
async fn people_in_rows(app: &App, rows: &mut [Value]) -> Result<()> {
    let owner = app.store.current_user_id();
    let mut owner_name = None;
    let mut session: Option<Value> = None;
    for row in rows {
        let Some(author) = row["author_id"].as_str().map(str::to_owned) else {
            continue;
        };
        if author != owner {
            if session.is_none() {
                let sid = row["session_id"].as_str().or(app
                    .chat_access
                    .as_ref()
                    .map(|access| access.session_id.as_str()));
                let Some(sid) = sid else { continue };
                session = app.store.get(&format!("session:{sid}")).await?;
            }
            let Some(session) = session.as_ref() else {
                continue;
            };
            if chat_people::is_guest(session, &author) {
                row["author_guest"] = json!(true);
            }
            if chat_people::speaker(session, &author)
                .is_some_and(|(_, role)| role == chat_people::STAFF)
            {
                row["author_staff"] = json!(true);
            }
        } else if row["role"] == "user" && row["author_name"].is_null() {
            if owner_name.is_none() {
                let profile = app.store.user_profile(owner).await?.unwrap_or_default();
                owner_name = Some(profile["display_name"].clone());
            }
            row["author_name"] = owner_name.clone().unwrap_or_default();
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
    shared_chat::actor(app) == app.store.current_user_id()
}
/// The sentence the payer `reader` gets for `run`, which the owner's catalog switch refused; its
/// record keeps only the neutral one. Made at every read, so it follows how long the run has
/// waited and whether credit is for sale now.
pub(crate) async fn payer_sentence(app: &App, run: &Value, reader: &str) -> Result<&'static str> {
    let (reason, stage) = if run["balance_wait"].is_object() {
        let mark = balance_wait::waiting(run);
        let stage = mark.map_or(Stage::Refused, |mark| mark.stage(crate::now()));
        (&run["balance_wait"]["reason"], stage)
    } else {
        (&run["catalog_refusal"]["reason"], Stage::Refused)
    };
    // A run refused before reasons were kept: the plan was the only one.
    let reason = catalog_switch::stored_reason(reason).unwrap_or(CatalogReason::NotIncluded);
    let reader = catalog_switch::payer_reader(&app.store.access_repository(), reader).await?;
    Ok(catalog_switch::text(reason, stage, reader))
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
    let theirs = shared_chat::actor(app) == party.requester;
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
/// "{name} (staff) asks to use {tool}" for a waiting call of somebody who is in chat `sid` as
/// staff, `None` for everyone else's.
async fn staff_ask(app: &App, sid: &str, requester: &str, tool: &Value) -> Result<Option<String>> {
    let session = app.store.get(&format!("session:{sid}")).await?;
    Ok(session
        .as_ref()
        .and_then(|session| chat_people::speaker(session, requester))
        .filter(|(_, role)| *role == chat_people::STAFF)
        .map(|(name, _)| {
            let tool = tool.as_str().unwrap_or("a tool");
            format!("{name} (staff) asks to use {tool}")
        }))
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
        let theirs = whose.requester == actor;
        // Their own run, or the credential its call uses: also who reads its raw error.
        let own = whose.credential.as_ref().unwrap_or(&whose.requester) == actor;
        if row["status"] == "waiting_approval" {
            row["can_decide"] = json!(decides);
            row["pending"] = waiting_call(app, &row["pending"], whose);
            if whose.requester != app.store.current_user_id() {
                // A website's script may not decide it in the owner's name (web/embed/embed-app.js).
                row["pending"]["by_other"] = json!(true);
                let sid = row["session_id"].as_str().unwrap_or_default();
                let ask = staff_ask(app, sid, &whose.requester, &row["pending"]["name"]).await?;
                if let Some(ask) = ask {
                    row["pending"]["asked_by"] = json!(ask);
                }
            }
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
            // Others in the chat read the row too, so it holds the neutral text; the person
            // the run is for reads why when they are also the one who pays.
            let run = app
                .store
                .get(&format!("run:{id}"))
                .await?
                .unwrap_or_default();
            let pays = run["error"] == OWNER_TEXT
                || run["balance_wait"]["owner"] == true
                || run["catalog_refusal"]["owner"] == true;
            if pays && run["requester_user_id"] == actor {
                row["error"] = json!(payer_sentence(app, &run, actor).await?);
            }
        }
        if !decides && !theirs {
            row["uncertain_calls"] = json!([]);
            row["tool_failure"] = Value::Null;
        }
        if !webagent_app_state::terminal(row["status"].as_str().unwrap_or_default()) {
            row["can_stop"] = json!(decides || theirs);
        }
    }
    Ok(())
}
