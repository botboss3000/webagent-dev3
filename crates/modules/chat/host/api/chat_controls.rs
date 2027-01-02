//! Composer choices belong to the user session; Rust retains model and mode authority.
use super::*;
use crate::model_selection::ModelSelectionStoreExt;
use crate::store::StoreRootExt;
use webagent_access::chat_people;
use webagent_chat::controls::Action;
/// Drops a saved pick the level may not use, and an effort above its highest.
pub(super) fn within_level(saved: &mut Value, allowed: &webagent_models::levels::Allowed) {
    if saved["entry_id"]
        .as_str()
        .is_some_and(|id| !allowed.has(id))
    {
        saved["entry_id"] = Value::Null;
        saved["effort"] = Value::Null;
    }
    if saved["effort"]
        .as_str()
        .is_some_and(|effort| !allowed.allows_effort(effort))
    {
        saved["effort"] = Value::Null;
    }
}
/// What `person` may use in chat `sid`; everything in a chat no person drives.
async fn level_of(
    app: &App,
    sid: &str,
    agent: &str,
    person: &str,
) -> anyhow::Result<webagent_models::levels::Allowed> {
    let session = app
        .store
        .get(&key("session", sid))
        .await?
        .unwrap_or_default();
    if !super::chat_sessions::persons_chat(&session) {
        return Ok(Default::default());
    }
    let access = crate::shared_chat::live_access(&app.store, person, sid, agent).await?;
    crate::chat_config::level_models(&app.store, agent, &access).await
}
async fn choices(app: &App, sid: &str) -> Result<Value, ApiError> {
    let agent = session_agent_id(app, sid).await?;
    let allowed = level_of(app, sid, &agent, crate::shared_chat::actor(app)).await?;
    let catalog = crate::chat_config::narrowed(
        &app.store.agent_model_catalog(&agent).await?,
        &agent,
        &allowed,
    );
    let mut saved = app.engine().session_chat_controls(sid).await?;
    within_level(&mut saved, &allowed);
    let mut models = Vec::new();
    // The default option is the text model of the chat's current mode.
    let mode = session_mode(app, sid).await?["execution_mode"].clone();
    let mut options = vec![(None, catalog.resolve_mode(&agent, mode.as_str()))];
    if let Some(roster) = catalog.agent_models.get(&agent) {
        for id in &roster.entry_ids {
            options.push((Some(id.as_str()), catalog.resolve_custom(&agent, id)));
        }
    }
    // Labels are public; connection documents and credential references are not.
    for (id, result) in options {
        let Ok(mut plan) = result else { continue };
        if app.pin_model_plan(&mut plan).await.is_err() {
            continue;
        }
        let Some(first) = plan.candidates.first() else {
            continue;
        };
        // An entry the owner's catalog switch refuses is not offered under its stand-in's name.
        if id.is_some_and(|id| first.entry_id != id) {
            continue;
        }
        let connected = first.platform.is_some()
            || app
                .store
                .model_credential(&catalog.owner_id, &first.credential_ref)
                .await?
                .is_some();
        let display = catalog
            .entries
            .get(&first.entry_id)
            .map(|entry| entry.display_name.as_str())
            .unwrap_or(&first.upstream_model);
        // Effort scales come from the live provider file; the agent's saved default
        // only counts while that file still supports it.
        let provider = first.transport.provider_id();
        let mut efforts = webagent_models::providers::efforts(provider, &first.upstream_model)
            .unwrap_or_default();
        efforts.levels.retain(|level| allowed.allows_effort(level));
        efforts.default = efforts.default.filter(|level| allowed.allows_effort(level));
        let default_effort = webagent_models::providers::supported(
            provider,
            &first.upstream_model,
            first.default_effort.as_deref(),
        )
        .or_else(|| efforts.default.clone());
        let roles: Vec<_> = catalog
            .agent_models
            .get(&agent)
            .into_iter()
            .flat_map(|roster| &roster.roles)
            .filter(|(_, assignment)| assignment.entry_id == first.entry_id)
            .map(|(role, _)| role)
            .collect();
        models.push(json!({"entry_id":id,"label":if id.is_none(){format!("Mode default · {display}")}else{display.to_owned()},
            "display":display,"model":first.upstream_model,"connected":connected,"roles":roles,
            "efforts":efforts.levels,"default_effort":default_effort,"provider_default_effort":efforts.default,
            "vision":first.vision}));
    }
    let config = crate::agents_api::modes_config(&app.store, &agent).await?;
    let mode = session_mode(app, sid).await?;
    let modes: Vec<Value> = config["execution_modes"]
        .as_array()
        .into_iter()
        .flatten()
        // Auto is off while other people are in the chat.
        .filter(|entry| mode["shared"] != true || entry["id"] != "auto")
        .map(
            |mode| json!({"id":mode["id"],"label":mode["label"],"description":mode["description"]}),
        )
        .collect();
    let chat = crate::chat_config::preferences(app, &agent).await?;
    let attachment_limits = uploads::limits(app, sid).await?;
    Ok(
        json!({"composer":{"attachments":true,"voice":true,"attachment_limits":{"max_file_size_mb":attachment_limits.max_file_size_mb,"max_per_message":attachment_limits.max_per_message}},"agent_id":agent,"model":saved,"models":models,"mode":{"execution_mode":mode["execution_mode"],"revision":mode["revision"]},
        "execution_modes":modes,"confirm_auto_mode":chat.confirm_auto_mode}),
    )
}
/// The newest call's context in request order for the context panel: tool schemas, each
/// part of the instructions, the history segments and the call-only guidance message. Only
/// known kinds and byte counts leave the stored report; null before any measured call.
fn context_layout(report: &Value) -> Value {
    const KINDS: [&str; 11] = [
        "prompt",
        "ability_guidance",
        "skills",
        "main_notes",
        "task_list",
        "skill_menu",
        "other",
        "skill",
        "summary",
        "mode",
        "history",
    ];
    let Some(schemas) = report["schemas_json_bytes"].as_u64() else {
        return Value::Null;
    };
    let parts = |field: &str| -> Vec<Value> {
        report[field]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|part| {
                let kind = part["kind"].as_str().filter(|kind| KINDS.contains(kind))?;
                let bytes = part["bytes"].as_u64()?;
                let tail = part["tail"].as_bool().unwrap_or(false);
                // A summary block's count of fold blocks it stands for (B1-15 after a merge).
                let blocks = part["blocks"].as_u64().unwrap_or(0);
                Some(json!({"kind":kind,"bytes":bytes,"tail":tail,"blocks":blocks}))
            })
            .take(512)
            .collect()
    };
    json!({"schemas_bytes":schemas,
        "instruction_bytes":report["instruction_json_bytes"].as_u64(),
        "instructions":parts("instruction_parts"),
        "history_bytes":report["history_json_bytes"].as_u64(),
        "history":parts("history_layout"),
        "per_step_bytes":report["projection_extra_bytes"].as_u64()})
}
pub(crate) async fn chat_usage_get(State(app): State<App>, Path(sid): Path<String>) -> Api {
    // The figures are of the whole chat: somebody who sees a part of it gets none.
    if crate::shared_chat::sees_part(&app) {
        return Ok(Json(json!({"usage":null,"latest":null})));
    }
    let totals = usage::public(
        &app.store
            .get(&format!("session_usage:{sid}"))
            .await?
            .unwrap_or(Value::Null),
    );
    // Only the newest run is shown, so only its view is read and decrypted.
    let views = app.store.newest_run_view(&sid).await?;
    let layout = views.as_ref().map_or(Value::Null, |view| {
        context_layout(&view["context_assembly_report"])
    });
    // The provider account's limits as of the newest call, when its provider reports them.
    let limits = views.as_ref().map_or(Value::Null, |view| {
        usage::limits(&view["usage"]["latest"]["limits"])
    });
    let runs = public_runs(&app, views.into_iter().collect()).await?;
    // A history the planner cannot read yet (a tool call mid-exchange) shows no estimate.
    let compact = super::panel_answer::compact_estimate(&app, &sid)
        .await
        .unwrap_or(Value::Null);
    let latest=runs.first().map(|run|json!({"id":run["id"],"status":run["status"],"error":run["error"],"model":run["model"],
        "context_summary":run["context_summary"],"context_controls":run["context_controls"],"usage":run["usage"],"compactions":run["compactions"],
        "context_layout":layout,"limits":limits,"compact":compact}));
    let held = crate::shared_chat::held(&app).await?;
    let mut latest = json!(latest);
    if latest.is_object() && !held.allows(Action::Context) {
        latest["context_layout"] = Value::Null;
        latest["compact"] = Value::Null;
    }
    // The owner's provider account is no business of a chat's visitors.
    if latest.is_object() && !held.allows(Action::Cost) {
        latest["limits"] = Value::Null;
    }
    Ok(Json(json!({"usage":held.usage(totals),"latest":latest})))
}
pub(crate) async fn chat_controls_get(State(app): State<App>, Path(sid): Path<String>) -> Api {
    let _guard = app.gate.lock().await;
    let mut shown = choices(&app, &sid).await?;
    // Left out here only: saving a choice reads the whole list.
    let held = crate::shared_chat::held(&app).await?;
    if !held.allows(Action::Model) {
        shown["models"] = json!([]);
        shown["model"]["entry_id"] = Value::Null;
        shown["model"]["effort"] = Value::Null;
    }
    if !held.allows(Action::Mode) {
        shown["execution_modes"] = json!([]);
    }
    shown["composer"]["attachments"] = json!(held.allows(Action::Attach));
    shown["composer"]["voice"] = json!(held.allows(Action::Dictation));
    // The browser and the agent's reason are the whole chat's; a joined person who sees a part
    // gets neither, like browser_status (EARLIER_PART_TOOLS).
    let (browser, home) = if held.allows(Action::Browser) && !crate::shared_chat::sees_part(&app) {
        chat_browser(&app, &sid).await?
    } else {
        (Value::Null, Value::Null)
    };
    shown["browser"] = browser;
    shown["browser_home"] = home;
    Ok(Json(shown))
}

/// The chat's browser for its switch (Chat options), only under the agent's `both` setting:
/// the browser in use (`server`, `own` or `unknown`), who chose it (`person` or `agent`) and the
/// agent's reason, which the person is shown; `chosen_by` is `away` while a run goes on in the
/// server browser since the app, or the person's own browser, was closed. Null for an agent that uses
/// one browser only, and while none has moved. Beside it the browser a run may leave and be brought
/// back to (`browser_choice::home`: `page` or `own`), or null.
async fn chat_browser(app: &App, sid: &str) -> Result<(Value, Value), ApiError> {
    use webagent_access::browser_choice as choice;
    let visibility = crate::session_agent_abilities(app, sid).await?;
    if !choice::reads_chat_record(&visibility) {
        return Ok((Value::Null, Value::Null));
    }
    let record = app
        .store
        .get(&format!("{}{sid}", choice::CHAT_RECORD))
        .await?
        .unwrap_or(Value::Null);
    let browser = choice::effective(&visibility);
    let home = choice::home(&visibility);
    let leaves = home.map_or(Value::Null, |home| json!(choice::label(home)));
    if home == Some(browser) {
        return Ok((Value::Null, leaves));
    }
    // A run's move counts only under the setting that lets it, not after a change to Both.
    let record = if choice::away_run(&record).is_some() && home.is_none() {
        Value::Null
    } else {
        record
    };
    let shown = json!({"browser":choice::label(browser),
        "chosen_by":record["set_by"],"reason":record["reason"]});
    Ok((shown, leaves))
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ChatModelBody {
    pub entry_id: Option<String>,
    pub expected_revision: u64,
    pub client_request_id: String,
    /// This conversation's effort for the chosen model; omitted means the model's saved default.
    #[serde(default)]
    pub effort: Option<String>,
}
pub(crate) async fn chat_model_set(
    State(app): State<App>,
    Path(sid): Path<String>,
    Json(body): Json<ChatModelBody>,
) -> Api {
    if body.client_request_id.is_empty() || body.client_request_id.len() > 128 {
        return Err(bad("Invalid request identifier"));
    }
    let _guard = app.gate.lock().await;
    let session = app
        .store
        .get(&key("session", &sid))
        .await?
        .ok_or_else(|| bad("Session not found"))?;
    if session["status"] == "archived" {
        return Err(conflict(
            "Unarchive this conversation before changing its model",
        ));
    }
    let options = choices(&app, &sid).await?;
    let fingerprint = digest(&json!([
        sid,
        body.entry_id,
        body.expected_revision,
        body.effort
    ]));
    let owner = app.store.current_user_id();
    let person = crate::shared_chat::actor(&app);
    let receipt = if person == owner {
        format!("receipt:chat_controls:{sid}:{}", body.client_request_id)
    } else {
        format!(
            "receipt:chat_controls:{sid}:{person}:{}",
            body.client_request_id
        )
    };
    if let Some(saved) = app.store.get(&receipt).await? {
        if saved["digest"] != fingerprint {
            return Err(conflict("Request identifier reused"));
        }
        return Ok(Json(saved["result"].clone()));
    }
    if options["model"]["revision"].as_u64() != Some(body.expected_revision) {
        return Err(conflict("Conversation model changed; reload the picker"));
    }
    let Some(chosen) = options["models"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|entry| entry["entry_id"] == json!(body.entry_id) && entry["connected"] == true)
    else {
        return Err(conflict("Selected model is unavailable or not connected"));
    };
    if body.effort.as_ref().is_some_and(|effort| {
        !chosen["efforts"]
            .as_array()
            .into_iter()
            .flatten()
            .any(|level| level == effort)
    }) {
        return Err(bad("Effort is not supported by the selected model"));
    }
    let revision = body
        .expected_revision
        .checked_add(1)
        .ok_or_else(|| bad("Model revision exhausted"))?;
    let saved = json!({"entry_id":body.entry_id,"effort":body.effort,"revision":revision});
    let controls_key = format!("session_chat_controls:{sid}");
    let record = chat_people::choices_put(
        app.store.get(&controls_key).await?.as_ref(),
        json!({"entry_id":null,"revision":0}),
        owner,
        person,
        saved.clone(),
    );
    // Later admissions read this preference; accepted runs retain their immutable plans.
    app.store
        .atomic_docs_event(
            vec![
                (controls_key, record),
                (receipt, json!({"digest":fingerprint,"result":saved})),
            ],
            &sid,
            "chat_model_changed",
            &super::chat_sessions::shared_payload(person == owner, &saved),
        )
        .await?;
    Ok(Json(saved))
}
// Composer revisions and Models-page role changes are consumed only at the next model-call
// boundary. The current call is never replayed; dispatch checks live grants anew.
pub(crate) async fn apply_chat_model_preference(app: &App, run: &mut Value) -> Result<bool> {
    let sid = run["session_id"]
        .as_str()
        .ok_or_else(|| anyhow!("Session missing"))?
        .to_owned();
    let sid = sid.as_str();
    // The choices of whoever asked for the run, never the chat's or the last speaker's.
    let person = run["requester_user_id"]
        .as_str()
        .unwrap_or(app.store.current_user_id())
        .to_owned();
    let engine = app.engine();
    let mut saved = engine.session_chat_controls_for(sid, &person).await?;
    // Admitted for someone who may not choose a model: the chat's own pick does not apply.
    if run["chat_model_fixed"] == true {
        saved["entry_id"] = Value::Null;
        saved["effort"] = Value::Null;
    }
    let revision = saved["revision"]
        .as_u64()
        .ok_or_else(|| anyhow!("Invalid model revision"))?;
    let catalog = app
        .store
        .agent_model_catalog(run["agent_id"].as_str().unwrap_or(""))
        .await?;
    let composer_changed = revision != run["chat_model_revision"].as_u64().unwrap_or(0);
    let roles_changed = catalog.revision != run["model_catalog_revision"].as_u64().unwrap_or(0);
    // A mode change picks that mode's text model at the next call, unless the chat chose one.
    let mode = engine.session_mode_for(sid, &person).await?["execution_mode"].clone();
    // A run a later release left on Auto-plus (`chat_model_auto_plus`, docs/auto-plus.md) goes
    // back to its mode's plan and the chat's own effort: this release never moves a chat, so it
    // only meets the field after a rollback.
    let left_auto_plus = run["chat_model_auto_plus"] == true;
    let mode_changed = mode != run["chat_model_mode"] || left_auto_plus;
    let agent = run["agent_id"]
        .as_str()
        .ok_or_else(|| anyhow!("Agent missing"))?
        .to_owned();
    // Backup policy edits apply from the next model call, like Models-page changes.
    let policy = json!(app.backup_policy(&agent).await);
    let mut changed = false;
    for field in [
        "selection_plan",
        "compaction_selection_plan",
        "run_status_selection_plan",
    ] {
        if run[field].is_object() && run[field]["backup_policy"] != policy {
            run[field]["backup_policy"] = policy.clone();
            changed = true;
        }
    }
    // A run admitted before Compaction or Run status had its own plan pins it at its next call.
    let unpinned = run.get("compaction_selection_plan").is_none()
        || run.get("run_status_selection_plan").is_none();
    if !composer_changed && !roles_changed && !mode_changed && !unpinned {
        return Ok(changed);
    }
    run["model_catalog_revision"] = json!(catalog.revision);
    run["chat_model_mode"] = mode.clone();
    if left_auto_plus {
        run["chat_model_auto_plus"] = json!(false);
        changed = true;
    }
    if roles_changed || unpinned {
        changed |= refresh_role_plans(app, &catalog, &agent, run).await?;
    }
    // A chat's own model choice outranks its agent's Standard role.
    let follows_role = saved["entry_id"].is_null();
    if !composer_changed && !left_auto_plus && !((roles_changed || mode_changed) && follows_role) {
        return Ok(changed);
    }
    let allowed = level_of(app, sid, &agent, &person).await?;
    within_level(&mut saved, &allowed);
    if left_auto_plus {
        run["chat_effort"] = saved["effort"].clone();
    }
    let chat_catalog = crate::chat_config::narrowed(&catalog, &agent, &allowed);
    let mut plan = match saved["entry_id"].as_str() {
        Some(entry) => chat_catalog.resolve_custom(&agent, entry)?,
        None => chat_catalog.resolve_mode(&agent, mode.as_str())?,
    };
    app.pin_model_plan(&mut plan).await?;
    if !composer_changed && json!(plan) == run["selection_plan"] {
        return Ok(changed);
    }
    let candidate = &plan.candidates[0];
    if candidate.platform.is_none()
        && app
            .store
            .model_credential(&catalog.owner_id, &candidate.credential_ref)
            .await?
            .is_none()
    {
        return Err(anyhow!("Selected model connection is unavailable"));
    }
    run["provider_selection"] = provider::ProviderSelection {
        provider: candidate.transport.provider_id(),
        model: candidate.upstream_model.clone(),
    }
    .value();
    run["selection_plan"] = json!(plan);
    run["failover_state"] = json!(model_selection::FailoverState::default());
    if composer_changed {
        // Applies to the chosen entry only; aliases use their own defaults.
        run["chat_effort"] = saved["effort"].clone();
        run["chat_model_revision"] = json!(revision);
    }
    run["attempt"] = json!(0);
    Ok(true)
}

/// Re-resolve the agent's Compaction and Run status slots after a Models-page change.
/// An unappointed role resolves like admission does (System default, else Modes default) and is
/// cleared only when that cannot resolve; an appointed role that fails keeps its pinned plan.
async fn refresh_role_plans(
    app: &App,
    catalog: &model_selection::Catalog,
    agent: &str,
    run: &mut Value,
) -> Result<bool> {
    let mut changed = false;
    for (role, plan_field, state_field) in [
        (
            model_selection::ModelRole::Compaction,
            "compaction_selection_plan",
            "compaction_failover_state",
        ),
        (
            model_selection::ModelRole::RunStatus,
            "run_status_selection_plan",
            "run_status_failover_state",
        ),
    ] {
        let assigned = catalog
            .agent_models
            .get(agent)
            .is_some_and(|models| models.roles.contains_key(&role));
        let resolved = match catalog.resolve_role(agent, role) {
            Ok(mut plan) => app.pin_model_plan(&mut plan).await.ok().map(|_| plan),
            Err(_) => None,
        };
        let plan = match resolved {
            Some(plan) => json!(plan),
            None if assigned => continue,
            None => Value::Null,
        };
        if run.get(plan_field).is_some() && plan == run[plan_field] {
            continue;
        }
        run[plan_field] = plan;
        run[state_field] = json!(model_selection::FailoverState::default());
        changed = true;
    }
    Ok(changed)
}

/// The agent's plan for one pinned role (Compaction or Run status), resolved and pinned;
/// `None` without a usable appointment.
pub(crate) async fn role_plan(
    app: &App,
    catalog: &model_selection::Catalog,
    agent: &str,
    role: model_selection::ModelRole,
) -> Option<model_selection::SelectionPlan> {
    let mut plan = catalog.resolve_role(agent, role).ok()?;
    app.pin_model_plan(&mut plan).await.ok()?;
    Some(plan)
}

#[cfg(test)]
#[path = "chat_controls_tests.rs"]
mod tests;
