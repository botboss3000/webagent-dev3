//! The tool approval decision: Approve or Deny on a waiting call's card, optionally saving
//! the approval for later matching calls ("Remember this approval") and, unless the person
//! unticks it, what the critical tool guard was shown with their answer, as an example to train
//! a guard model later.
use super::{
    access::saved_approvals, anyhow, bad, conflict, digest, json, key, public_run, required,
    session_ability_state, session_agent_abilities, session_mode, status, Api, ApiError, App, Json,
    Path, State, StatusCode, SystemTime, Uuid, Value, UNIX_EPOCH,
};
use crate::store::participation::ParticipationStoreExt;
use crate::store::StoreRootExt;
use webagent_app_models::ModelsAppExt;

/// The chat's saved guard examples; the `session_id` inside erases them with the chat.
fn examples_key(sid: &str) -> String {
    format!("guard_examples:{sid}")
}
/// Examples one chat keeps; the oldest are dropped first.
const MAX_EXAMPLES: usize = 50;

/// `doc` with the guard's question `input` about the waiting call and the person's answer added.
fn with_example(doc: &Value, sid: &str, pending: &Value, input: Value, decision: &str) -> Value {
    let guard = &pending["guard"];
    let mut examples = doc["examples"].as_array().cloned().unwrap_or_default();
    examples.push(
        json!({"at":webagent_host_core::now(),"tool":pending["name"],"input":input,
        "verdict":guard["verdict"],"confidence":guard["confidence"],"message":guard["message"],
        "model":guard["model"],"passed":guard["passed"],"error":guard["error"],
        "decision":decision}),
    );
    let excess = examples.len().saturating_sub(MAX_EXAMPLES);
    examples.drain(..excess);
    json!({"schema_version":1,"session_id":sid,"examples":examples})
}

pub(crate) async fn approval(
    State(app): State<App>,
    Path(id): Path<String>,
    Json(body): Json<Value>,
) -> Api {
    let req = required(&body, "client_request_id", 128)?;
    let decision = required(&body, "decision", 20)?;
    if !matches!(decision, "approve" | "deny") {
        return Err(bad("Invalid approval decision"));
    }
    // A visitor answers this one call; saved approvals are for people who can take them back.
    if app.identity.as_ref().is_some_and(|caller| {
        caller.kind == webagent_access::identity::CredentialKind::HandoverPage
    }) && (body.get("remember").is_some() || body.get("remember_messaging_route").is_some())
    {
        return Err(bad("This approval cannot be remembered"));
    }
    let save_example = match body.get("save_example") {
        None => false,
        Some(choice) => choice
            .as_bool()
            .ok_or_else(|| bad("Invalid save example choice"))?,
    };
    if save_example && !crate::shared_projection::may_save_example(&app) {
        return Err(bad("This check cannot be saved"));
    }
    let _guard = app.gate.lock().await;
    let receipt_key = format!(
        "receipt:approval:{id}:{}:{req}",
        crate::shared_chat::actor(&app)
    );
    if let Some(r) = app.store.get(&receipt_key).await? {
        if r["digest"] != digest(&body) {
            return Err(conflict("Identifier reused"));
        }
        return shown(&app, r["result"].clone()).await;
    }
    let view = app
        .store
        .runs_with_status(&["waiting_approval"])
        .await?
        .into_iter()
        .find(|r| r["pending"]["id"] == id)
        .ok_or_else(|| ApiError(StatusCode::NOT_FOUND, "Approval not found".into()))?;
    let mut run = app
        .run(
            view["id"]
                .as_str()
                .ok_or_else(|| anyhow!("Run without an ID"))?,
        )
        .await?;
    if status(&run) != "waiting_approval" {
        return Err(conflict("Approval is no longer pending"));
    }
    let sid_owned = run["session_id"]
        .as_str()
        .ok_or_else(|| anyhow!("Run without a session"))?
        .to_owned();
    let sid = sid_owned.as_str();
    if !webagent_actions::outcome::may_confirm_new_intent(
        &run,
        app.store.current_user_id(),
        crate::shared_chat::actor(&app),
    ) {
        return Err(ApiError(
            StatusCode::FORBIDDEN,
            "Only the requesting user may confirm an additional matching action".into(),
        ));
    }
    if let Some(owner) = run["pending"]["authorization"]["owner_user_id"].as_str() {
        if owner != crate::shared_chat::actor(&app) {
            return Err(ApiError(
                StatusCode::FORBIDDEN,
                "Only the credential owner may authorize this tool".into(),
            ));
        }
    }
    // Deciding counts as a look at the chat: its push notification stays quiet.
    webagent_notifications::push::presence::seen(crate::shared_chat::actor(&app), sid, None);
    if !crate::credential_authorization::valid(&app.store, &run, &run["pending"]).await? {
        run["pending"]["state"] = json!("cancelled");
        run["pending"]["decision"] = Value::Null;
        run["pending"]["human_approved"] = json!(false);
        run["status"] = json!("stopped");
        app.save(&mut run).await?;
        return Err(conflict("Credential authorization changed"));
    }
    if !app.store.participation_allows_run(&run).await? {
        return Err(conflict("Agent is inactive or participation changed"));
    }
    if crate::session_messaging::owns(run["pending"]["name"].as_str().unwrap_or("")) {
        if crate::shared_chat::actor(&app) != app.store.current_user_id() {
            return Err(ApiError(
                StatusCode::FORBIDDEN,
                "Only the private owner can approve messaging".into(),
            ));
        }
        let name = run["pending"]["name"]
            .as_str()
            .ok_or_else(|| anyhow!("Pending call without a name"))?;
        if decision == "approve" {
            let fresh =
                crate::session_messaging::binding(&app, &run, name, &run["pending"]["arguments"])
                    .await
                    .map_err(|_| conflict("Messaging destination changed"))?;
            if fresh != run["pending"]["messaging_binding"] {
                return Err(conflict(
                    "Messaging destination changed; request a fresh approval",
                ));
            }
        }
        if body
            .get("remember_messaging_route")
            .is_some_and(|v| !v.is_boolean())
        {
            return Err(bad("Invalid remember route choice"));
        }
        if body["remember_messaging_route"] == true {
            if decision != "approve" || run["pending"]["messaging_can_remember"] != true {
                return Err(bad("This approval cannot grant a route"));
            }
        }
    } else if body.get("remember_messaging_route").is_some() {
        return Err(bad("Messaging route choice is not applicable"));
    }
    // "Continue in Ask mode" on an Auto request approves the call with Ask as its target:
    // the mode tool then enters Ask instead, so the agent continues with approvals on.
    let to_ask = match body.get("alternate_mode") {
        None => false,
        Some(mode) if mode == "ask" => {
            if decision != "approve"
                || run["pending"]["name"] != "set_execution_mode"
                || run["pending"]["arguments"]["mode"] != "auto"
            {
                return Err(bad(
                    "Alternate mode applies only when approving a switch to Auto",
                ));
            }
            true
        }
        Some(_) => return Err(bad("Invalid alternate mode")),
    };
    // "Remember this approval": only on a call whose card offered it, chosen by the chat owner
    // for the owner's own run (see webagent_access::saved_approvals).
    let remember = match body.get("remember") {
        None | Some(Value::Null) => None,
        Some(choice) => {
            let choice = saved_approvals::Choice::parse(choice)
                .map_err(|_| bad("Invalid remember choice"))?;
            if decision != "approve" || !run["pending"]["remember"].is_object() {
                return Err(bad("This approval cannot be remembered"));
            }
            let owner = app.store.current_user_id();
            if crate::shared_chat::actor(&app) != owner
                || run["requester_user_id"]
                    .as_str()
                    .is_some_and(|requester| requester != owner)
            {
                return Err(ApiError(
                    StatusCode::FORBIDDEN,
                    "Only the chat owner can save approvals for their own runs".into(),
                ));
            }
            if choice.agent_wide && run["pending"]["remember"]["agent_wide"] != true {
                return Err(bad("Agent-wide saved approvals are switched off"));
            }
            Some(choice)
        }
    };
    let agent_owned = run["agent_id"]
        .as_str()
        .unwrap_or("shared_default")
        .to_owned();
    let agent_id = agent_owned.as_str();
    let access = crate::shared_chat::live_access(
        &app.store,
        run["requester_user_id"]
            .as_str()
            .unwrap_or(app.store.current_user_id()),
        sid,
        agent_id,
    )
    .await
    .map_err(|_| conflict("Access changed; approval is invalid"))?;
    if !access.admitted() || !app.run_model_authorized(&run).await {
        run["status"] = json!("stopped");
        run["pending"]["decision"] = Value::Null;
        app.save(&mut run).await?;
        return Err(conflict("Access changed; approval is invalid"));
    }
    let mode_revision = session_mode(&app, sid).await?["revision"]
        .as_u64()
        .unwrap_or(0);
    let visibility = session_agent_abilities(&app, sid).await?;
    let ability_state = session_ability_state(&app, sid).await?;
    if run["pending"]["access_revision"] != json!(access.revision)
        || run["pending"]["mode_revision"].as_u64().unwrap_or(0) != mode_revision
        || run["pending"]["visibility_revision"].as_u64().unwrap_or(0)
            != visibility["revision"].as_u64().unwrap_or(0)
        || run["pending"]["ability_state_revision"]
            .as_u64()
            .unwrap_or(0)
            != ability_state["revision"].as_u64().unwrap_or(0)
    {
        if !run["pending"]["authorization"].is_null() {
            run["pending"]["state"] = json!("cancelled");
            run["pending"]["decision"] = Value::Null;
            run["pending"]["human_approved"] = json!(false);
            run["status"] = json!("stopped");
            app.save(&mut run).await?;
            return Err(conflict(
                "Policy or session mode changed; owner authorization cancelled",
            ));
        }
        // Settings or the session mode changed since the card appeared. The user's click is
        // still their decision: the call takes the current revisions, and dispatch checks it
        // against the current settings and this user's access before anything runs
        // (`foreground_authorized`), refusing it with a reason when it is no longer allowed.
        // A changed setting never cancels the card (docs/tool-policy.md).
        let current = json!({"access_revision": access.revision, "mode_revision": mode_revision,
            "visibility_revision": visibility["revision"].as_u64().unwrap_or(0),
            "ability_state_revision": ability_state["revision"].as_u64().unwrap_or(0)});
        let stale_id = run["pending"]["id"].clone();
        for (key, value) in current.as_object().into_iter().flatten() {
            run["pending"][key] = value.clone();
            if let Some(items) = run["batch"].as_array_mut() {
                for item in items
                    .iter_mut()
                    .filter(|item| item["pending"]["id"] == stale_id)
                {
                    item["pending"][key] = value.clone();
                }
            }
        }
    }
    // The saved approval is written with the decision, from the fresh policy's switches.
    let saved = match remember {
        None => None,
        Some(choice) => {
            let settings = access.saved_approvals;
            let fingerprint = run["pending"]["remember"]["fingerprint"]
                .as_str()
                .filter(|fingerprint| !fingerprint.is_empty())
                .ok_or_else(|| bad("This approval cannot be remembered"))?;
            if !settings.enabled || (choice.agent_wide && !settings.agent_wide) {
                return Err(conflict("Saved approvals are switched off"));
            }
            let always_free: Vec<String> = run["pending"]["remember"]["free"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|name| name.as_str().map(str::to_owned))
                .collect();
            let saved_key = saved_approvals::key(agent_id);
            let current = app.store.get(&saved_key).await?.unwrap_or(Value::Null);
            let created_ms = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map_or(0, |elapsed| {
                    u64::try_from(elapsed.as_millis()).unwrap_or(u64::MAX)
                });
            let entry = saved_approvals::NewEntry {
                id: &Uuid::new_v4().to_string(),
                choice,
                tool: run["pending"]["name"].as_str().unwrap_or(""),
                args: &run["pending"]["arguments"],
                session_id: sid,
                agent_id,
                owner: app.store.current_user_id(),
                fingerprint,
                created_ms,
                always_free: &always_free,
            }
            .to_value();
            Some((saved_key, saved_approvals::add(&current, entry)))
        }
    };
    if crate::session_messaging::owns(run["pending"]["name"].as_str().unwrap_or("")) {
        run["pending"]["remember_messaging_route"] =
            json!(body["remember_messaging_route"] == true);
    }
    // What the guard was shown leaves the run with the decision, kept only as the person chose.
    let shown_input = run["pending"]["id"]
        .as_str()
        .map(str::to_owned)
        .and_then(|id| run["guard_inputs"].as_object_mut()?.remove(&id));
    let example = match shown_input.filter(|_| save_example) {
        None => None,
        Some(input) => {
            let key = examples_key(sid);
            let doc = app.store.get(&key).await?.unwrap_or(Value::Null);
            let doc = with_example(&doc, sid, &run["pending"], input, decision);
            Some((key, doc))
        }
    };
    run["pending"]["decision"] = json!(decision);
    if to_ask {
        run["pending"]["alternate_mode"] = json!("ask");
    }
    run["status"] = json!(if app.shutoff().await? {
        "stopped"
    } else {
        "queued"
    });
    let result = public_run(&run);
    app.store
        .atomic_docs_event(
            [
                (
                    key(
                        "run",
                        run["id"].as_str().expect("stored runs carry their ID"),
                    ),
                    run.clone(),
                ),
                (receipt_key, json!({"digest":digest(&body),"result":result})),
            ]
            .into_iter()
            .chain(saved)
            .chain(example)
            .collect(),
            run["session_id"]
                .as_str()
                .expect("stored runs carry their session"),
            "run_status",
            &result,
        )
        .await?;
    shown(&app, result).await
}
/// The decided run as this reader may see it; the stored receipt keeps the whole row.
async fn shown(app: &App, row: Value) -> Api {
    let mut rows = vec![row];
    crate::shared_projection::runs(app, &mut rows).await?;
    Ok(Json(rows.remove(0)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_chat_keeps_its_newest_examples() {
        let pending = json!({"name":"send","guard":{"verdict":"unclear","passed":false}});
        let mut doc = Value::Null;
        for n in 0..=MAX_EXAMPLES {
            doc = with_example(&doc, "s", &pending, json!({"n":n}), "deny");
        }
        let examples = doc["examples"].as_array().unwrap();
        assert_eq!(examples.len(), MAX_EXAMPLES);
        assert_eq!(examples[0]["input"]["n"], 1);
        assert_eq!(examples[0]["verdict"], "unclear");
        assert_eq!(examples[0]["decision"], "deny");
        // The chat's id is what erases the document with it.
        assert_eq!(doc["session_id"], "s");
    }
}
