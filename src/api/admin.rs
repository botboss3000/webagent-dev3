//! HTTP handlers for admin operations.
use super::*;
pub(crate) async fn overview(State(app): State<App>) -> Api {
    // Installation status must not reveal another owner\'s device authorization code.
    let operator = app
        .store
        .agent_authority(app.store.current_user_id(), app.store.current_agent_id())
        .await
        .is_ok_and(|r| r["can_manage"] == true);
    let login=app.login.read().await.clone().filter(|_|operator).filter(|v|v["connection_id"].is_null()).map(|v|json!({"verification_url":v["verification_url"],"user_code":v["user_code"],"status":v["status"]}));
    let mut runs = app.store.active_runs().await?;
    runs.extend(app.store.recent_runs(None).await?);
    let runs = runs.iter().map(public_run).collect::<Vec<_>>();
    Ok(Json(
        json!({"shutoff":app.shutoff().await?,"provider":{"connected":if operator {Some(app.store.get("provider_tokens").await?.is_some())}else{None},"login":login},
        "model":if operator {app.store.agent_model().await?["model"].clone()}else{Value::Null},"runs":runs}),
    ))
}
pub(crate) fn requested_selection(
    body: &Value,
) -> std::result::Result<provider::ProviderSelection, ApiError> {
    required(body, "model", 128)?;
    provider::ProviderSelection::parse(body, DEFAULT_AGENT_MODEL)
        .map_err(|_| bad("Invalid model or unsupported provider"))
}
pub(crate) async fn settings(State(app): State<App>, Json(body): Json<Value>) -> Api {
    require_agent_operator(&app, app.store.current_agent_id()).await?;
    let selection = requested_selection(&body)?;
    let _guard = app.gate.lock().await;
    let value = selection.value();
    app.store.save_agent_model(&value).await?;
    Ok(Json(value))
}
pub(crate) async fn admin_agent_view(app: &App, id: &str) -> std::result::Result<App, ApiError> {
    let mut scoped = app.clone();
    scoped.store = app
        .store
        .for_agent(id)
        .await
        .map_err(|_| ApiError(StatusCode::NOT_FOUND, "Agent not found".into()))?;
    let exists: Option<String> = sqlx::query_scalar("SELECT id FROM agents WHERE id=?")
        .bind(id)
        .fetch_optional(&scoped.store.agent_pool)
        .await
        .map_err(anyhow::Error::from)?;
    if exists.is_none() {
        return Err(ApiError(StatusCode::NOT_FOUND, "Agent not found".into()));
    }
    Ok(scoped)
}
// Model-only persisted settings retain the original subscription default.
pub(crate) async fn agent_model(State(app): State<App>, Path(id): Path<String>) -> Api {
    require_agent_operator(&app, &id).await?;
    let app = admin_agent_view(&app, &id).await?;
    let mut value = app.selection().await?.value();
    value["id"] = json!(id);
    Ok(Json(value))
}
pub(crate) async fn agent_model_set(
    State(app): State<App>,
    Path(id): Path<String>,
    Json(body): Json<Value>,
) -> Api {
    require_agent_operator(&app, &id).await?;
    let app = admin_agent_view(&app, &id).await?;
    let selection = requested_selection(&body)?;
    let _guard = app.gate.lock().await;
    let value = selection.value();
    app.store.save_agent_model(&value).await?;
    let mut result = value;
    result["id"] = json!(id);
    Ok(Json(result))
}
// The original v3 seed used gpt-5.4. Move that exact old default once,
// while leaving any other explicitly selected model untouched.
pub(crate) async fn migrate_default_agent_model(store: &Store) -> Result<()> {
    const MARKER: &str = "migration:default_model_gpt_6_luna";
    if store.get(MARKER).await?.is_some() {
        return Ok(());
    }
    let mut value = store.agent_model().await?;
    if value["model"] == "gpt-5.4" {
        value["model"] = json!(DEFAULT_AGENT_MODEL);
        store.save_agent_model(&value).await?;
    }
    store.put(MARKER, &json!({"complete":true})).await?;
    Ok(())
}
pub(crate) async fn migrate_provider_selection(store: &Store) -> Result<()> {
    let value = store.agent_model().await?;
    let selection = provider::ProviderSelection::parse(&value, DEFAULT_AGENT_MODEL)?;
    let normalized = selection.value();
    if value != normalized {
        store.save_agent_model(&normalized).await?;
    }
    Ok(())
}

pub(crate) async fn ability_catalog(State(app): State<App>) -> Api {
    let visibility = Value::Null;
    Ok(Json(json!({"catalog_version":app.abilities.version(),
        "visibility_revision":visibility["revision"],
        "abilities":app.abilities.catalog_with(&visibility, &Value::Null)})))
}
pub(crate) async fn agent_ability_catalog(State(app): State<App>, Path(id): Path<String>) -> Api {
    let app = admin_agent_view(&app, &id).await?;
    let visibility = agent_abilities(&app).await?;
    Ok(Json(json!({"catalog_version":app.abilities.version(),
        "revision":visibility["revision"],"visibility":visibility["visibility"],
        "skill_visibility":visibility["skill_visibility"],"tool_modes":visibility["tool_modes"],
        "abilities":app.abilities.configuration_catalog(&visibility)})))
}
// Same fresh-agent Prompt / Skills / Tools composition as the v2 Abilities
// overview. V3 has no provider tokenizer yet, so the numbers are explicit
// character-based estimates over the actual persisted slots and sent schemas.
pub(crate) fn estimated_tokens(text: &str) -> usize {
    text.chars().count().div_ceil(4)
}
/// Revision stamp over every input the composition estimate reads: the catalog
/// guidance version, this agent's ability visibility revision and the
/// prompt-slot rows. The abilities overview polls it often and
/// rebuilds the estimate only when it moves, so it must cover every input.
pub(crate) fn composition_revision(
    catalog_version: &str,
    visibility: &Value,
    prompt_slots: (i64, i64, i64),
) -> String {
    let (slots, updated, revisions) = prompt_slots;
    format!(
        "{catalog_version}:{}:{slots}:{updated}:{revisions}",
        visibility["revision"].as_u64().unwrap_or(0),
    )
}
/// Capability levels hold each tool's Off (its permission deny), so a toggle there moves
/// the composition stamp too.
async fn levels_stamp(app: &App, id: &str) -> Result<u64> {
    let levels = app.store.capability_levels(id).await?;
    Ok(levels.revision
        + levels
            .levels
            .values()
            .map(|level| level.revision)
            .sum::<u64>())
}
/// `sent` names the tools a model call would receive; one switched Off counts only in
/// the potential.
pub(crate) async fn agent_context_composition(
    State(app): State<App>,
    Path(id): Path<String>,
    sent: impl Fn(&str) -> bool,
) -> Api {
    let levels = levels_stamp(&app, &id).await?;
    let app = admin_agent_view(&app, &id).await?;
    let slots = app.store.list_prompt_slots().await?;
    let visibility = agent_abilities(&app).await?;
    let revision = format!(
        "{}:{levels}",
        composition_revision(
            app.abilities.version(),
            &visibility,
            app.store.prompt_slot_stamp().await?,
        )
    );
    // Base instructions and every prompt slot are always in the prompt.
    let base_tokens = estimated_tokens(provider::DEFAULT_INSTRUCTIONS);
    let mut prompt_slots = Vec::new();
    let mut slot_tokens = 0;
    for slot in slots {
        let content = slot["content"].as_str().unwrap_or("").trim();
        if content.is_empty() {
            continue;
        }
        let tokens = estimated_tokens(content);
        slot_tokens += tokens;
        prompt_slots.push(json!({"name":slot["slot_name"],"tokens":tokens}));
    }
    let prompt_tokens = base_tokens + slot_tokens;
    // Guidance arrives one line at a time, so an ability, its skills and its tools each
    // carry their own share of the estimate and the parts add up to the whole.
    let lines = app
        .abilities
        .guidance_lines(&visibility, &Value::Null, &sent);
    let schemas = app.abilities.all_schemas();
    let mut offered_tokens: std::collections::BTreeMap<String, usize> = Default::default();
    for schema in app
        .abilities
        .schemas_with(&json!([]), &visibility, &Value::Null)
    {
        if let Some(name) = schema["name"].as_str() {
            offered_tokens.insert(name.to_owned(), estimated_tokens(&schema.to_string()));
        }
    }
    let mut prompt_sources = vec![json!({"label":"Base instructions","tokens":base_tokens})];
    prompt_sources.extend(
        prompt_slots
            .iter()
            .map(|slot| json!({"label":slot["name"],"tokens":slot["tokens"]})),
    );
    let mut groups: Vec<Value> = Vec::new();
    let mut positions: std::collections::BTreeMap<String, usize> = Default::default();
    let mut skill_sources: Vec<Value> = Vec::new();
    let mut tool_sources: Vec<Value> = Vec::new();
    for item in app.abilities.configuration_catalog(&visibility) {
        let id = item["id"].as_str().unwrap_or_default().to_owned();
        let group = item["group"].as_str().unwrap_or_default().to_owned();
        let group_name = item["group_name"]
            .as_str()
            .unwrap_or(group.as_str())
            .to_owned();
        // The ability's own line is its header and core guidance.
        let own = lines
            .iter()
            .find(|line| line.ability == id && line.kind == "ability");
        let own_now = own.map_or(0, |line| estimated_tokens(&line.now));
        let own_potential = own.map_or(0, |line| estimated_tokens(&line.potential));
        let mut skills = Vec::new();
        let mut guidance_now = own_now;
        let mut guidance_potential = own_potential;
        for line in lines
            .iter()
            .filter(|line| line.ability == id && line.kind != "ability" && line.kind != "tool")
        {
            let now = estimated_tokens(&line.now);
            let potential = estimated_tokens(&line.potential);
            guidance_now += now;
            guidance_potential += potential;
            skills.push(json!({"name":line.name,"now":now,"potential":potential}));
        }
        let mut tools = Vec::new();
        for tool in item["tools"].as_array().cloned().unwrap_or_default() {
            let name = tool["name"].as_str().unwrap_or_default().to_owned();
            let skill = lines
                .iter()
                .find(|line| line.ability == id && line.kind == "tool" && line.name == name);
            let skill_now = skill.map_or(0, |line| estimated_tokens(&line.now));
            let skill_potential = skill.map_or(0, |line| estimated_tokens(&line.potential));
            let schema = if tool["supported"].as_bool() == Some(true) {
                schemas
                    .iter()
                    .find(|schema| schema["name"].as_str() == Some(name.as_str()))
            } else {
                None
            };
            let schema_potential = schema.map_or(0, |schema| estimated_tokens(&schema.to_string()));
            let schema_now = if sent(&name) {
                offered_tokens.get(&name).copied().unwrap_or(0)
            } else {
                0
            };
            guidance_now += skill_now;
            guidance_potential += skill_potential;
            tools.push(json!({"name":name,"supported":tool["supported"],
                "schema_now":schema_now,"schema_potential":schema_potential,
                "skill_now":skill_now,"skill_potential":skill_potential}));
        }
        let now = guidance_now
            + tools
                .iter()
                .map(|tool| tool["schema_now"].as_u64().unwrap_or(0) as usize)
                .sum::<usize>();
        let potential = guidance_potential
            + tools
                .iter()
                .map(|tool| tool["schema_potential"].as_u64().unwrap_or(0) as usize)
                .sum::<usize>();
        if guidance_now > 0 {
            skill_sources.push(json!({"label":item["name"],"tokens":guidance_now}));
        }
        for tool in &tools {
            let tokens = tool["schema_now"].as_u64().unwrap_or(0) as usize;
            if tokens > 0 {
                tool_sources.push(json!({"label":tool["name"],"tokens":tokens}));
            }
        }
        let ability = json!({"id":id,"name":item["name"],"now":now,"potential":potential,
            "guidance":{"now":own_now,"potential":own_potential},
            "tools":tools,"skills":skills});
        if let Some(&at) = positions.get(&group) {
            let entry = &mut groups[at];
            entry["now"] = json!(entry["now"].as_u64().unwrap_or(0) + now as u64);
            entry["potential"] = json!(entry["potential"].as_u64().unwrap_or(0) + potential as u64);
            entry["abilities"]
                .as_array_mut()
                .expect("abilities list")
                .push(ability);
        } else {
            positions.insert(group.clone(), groups.len());
            groups.push(
                json!({"id":group,"name":group_name,"now":now,"potential":potential,
                "abilities":[ability]}),
            );
        }
    }
    let sum = |sources: &Vec<Value>| -> usize {
        sources
            .iter()
            .map(|source| source["tokens"].as_u64().unwrap_or(0) as usize)
            .sum()
    };
    let skill_tokens = sum(&skill_sources);
    let tool_tokens = sum(&tool_sources);
    Ok(Json(json!({
        "tokens":prompt_tokens + skill_tokens + tool_tokens,
        "estimated":true,
        "revision":revision,
        "breakdown":{"system_prompt":{"tokens":prompt_tokens},
            "skills":{"tokens":skill_tokens},"tools":{"tokens":tool_tokens}},
        "sources":{"system_prompt":prompt_sources,"skills":skill_sources,
            "tools":tool_sources},
        "prompt":{"base":base_tokens,"slots":prompt_slots,"now":prompt_tokens},
        "groups":groups
    })))
}
/// Cheap composition revision for the overview poll: the same stamp the full
/// estimate carries, computed without building it. Manager authority only, like
/// the estimate itself.
pub(crate) async fn agent_context_composition_revision(
    State(app): State<App>,
    Path(id): Path<String>,
) -> Api {
    let levels = levels_stamp(&app, &id).await?;
    let app = admin_agent_view(&app, &id).await?;
    let visibility = agent_abilities(&app).await?;
    let revision = format!(
        "{}:{levels}",
        composition_revision(
            app.abilities.version(),
            &visibility,
            app.store.prompt_slot_stamp().await?,
        )
    );
    Ok(Json(json!({"revision":revision})))
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct AbilityVisibilityBody {
    pub(crate) visibility: String,
    pub(crate) expected_revision: u64,
}
pub(crate) async fn agent_ability_visibility_set(
    State(app): State<App>,
    Path((id, ability_id)): Path<(String, String)>,
    Json(body): Json<AbilityVisibilityBody>,
) -> Api {
    let app = admin_agent_view(&app, &id).await?;
    if !app.abilities.known(&ability_id) {
        return Err(bad("Unknown ability ID"));
    }
    if !matches!(body.visibility.as_str(), "off" | "loaded" | "on_request") {
        return Err(bad("Invalid ability visibility"));
    }
    let _guard = app.gate.lock().await;
    let mut value = agent_abilities(&app).await?;
    if value["revision"] != body.expected_revision {
        return Err(conflict("Agent ability revision changed"));
    }
    let old = value["visibility"][&ability_id]
        .as_str()
        .unwrap_or("on_request");
    if old == body.visibility {
        return Ok(Json(value));
    }
    value["revision"] = json!(body.expected_revision + 1);
    value["visibility"][&ability_id] = json!(body.visibility);
    app.store
        .save_agent_abilities(&value, body.expected_revision)
        .await?;
    // Configuration applies at the next step: policy and tool decisions are re-read per
    // model call and before every tool, so running work is not stopped; only approvals
    // waiting under the old settings are revoked.
    phase3_api::revoke_waiting_approvals(
        &app,
        Some(&id),
        "this agent's ability visibility changed",
    )
    .await?;
    Ok(Json(value))
}
pub(crate) async fn agent_ability_skill_visibility_set(
    State(app): State<App>,
    Path((id, ability_id)): Path<(String, String)>,
    Json(body): Json<AbilityVisibilityBody>,
) -> Api {
    let app = admin_agent_view(&app, &id).await?;
    if !app.abilities.known(&ability_id) {
        return Err(bad("Unknown ability ID"));
    }
    if !matches!(body.visibility.as_str(), "off" | "loaded" | "on_request") {
        return Err(bad("Invalid skill visibility"));
    }
    if app.abilities.skill_is_core(&ability_id) {
        return Err(bad("Core skills are always loaded"));
    }
    let _guard = app.gate.lock().await;
    let mut value = agent_abilities(&app).await?;
    if value["revision"] != body.expected_revision {
        return Err(conflict("Agent ability revision changed"));
    }
    let old = value["skill_visibility"][&ability_id]
        .as_str()
        .unwrap_or(app.abilities.skill_default_mode(&ability_id));
    if old == body.visibility {
        return Ok(Json(value));
    }
    value["revision"] = json!(body.expected_revision + 1);
    value["skill_visibility"][&ability_id] = json!(body.visibility);
    app.store
        .save_agent_abilities(&value, body.expected_revision)
        .await?;
    // Configuration applies at the next step: policy and tool decisions are re-read per
    // model call and before every tool, so running work is not stopped; only approvals
    // waiting under the old settings are revoked.
    phase3_api::revoke_waiting_approvals(&app, Some(&id), "this agent's skill visibility changed")
        .await?;
    Ok(Json(value))
}
pub(crate) async fn agent_tool_mode_set(
    State(app): State<App>,
    Path((id, ability_id, tool_name)): Path<(String, String, String)>,
    Json(body): Json<AbilityVisibilityBody>,
) -> Api {
    let app = admin_agent_view(&app, &id).await?;
    if !app.abilities.has_tool(&ability_id, &tool_name) {
        return Err(bad("Unknown ability tool"));
    }
    if !matches!(body.visibility.as_str(), "off" | "loaded" | "on_request") {
        return Err(bad("Invalid tool mode"));
    }
    if webagent_abilities::tool_definitions::is_core(&tool_name) {
        return Err(bad("Core tools are always loaded"));
    }
    let _guard = app.gate.lock().await;
    let mut value = agent_abilities(&app).await?;
    if value["revision"] != body.expected_revision {
        return Err(conflict("Agent ability revision changed"));
    }
    if value["tool_modes"][&tool_name] == body.visibility {
        return Ok(Json(value));
    }
    value["revision"] = json!(body.expected_revision + 1);
    value["tool_modes"][&tool_name] = json!(body.visibility);
    app.store
        .save_agent_abilities(&value, body.expected_revision)
        .await?;
    // Configuration applies at the next step: policy and tool decisions are re-read per
    // model call and before every tool, so running work is not stopped; only approvals
    // waiting under the old settings are revoked.
    phase3_api::revoke_waiting_approvals(&app, Some(&id), "this agent's tool modes changed")
        .await?;
    Ok(Json(value))
}
// Tenant connections are the sole credential authority after the catalog migration.
// Retire the global route so installation oversight cannot bypass connection ownership.
pub(crate) async fn provider_start(State(app): State<App>) -> Api {
    require_agent_operator(&app, "shared_default").await?;
    Err(conflict(
        "Use the selected agent's Models page to authorize a connection",
    ))
}
/// A device authorization belongs to one connection. Never copy subscription tokens.
pub(crate) async fn provider_start_for(
    app: App,
    credential_ref: String,
    connection_id: Option<String>,
) -> Api {
    app.models_runtime()
        .provider_start_for(credential_ref, connection_id)
        .await
        .map_err(Into::into)
}
pub(crate) async fn provider_logout(State(app): State<App>) -> Api {
    require_agent_operator(&app, "shared_default").await?;
    // Revocation belongs to the owner-scoped catalog, never a global token deletion.
    Err(conflict(
        "Use the selected agent's Models page to revoke a connection",
    ))
}

#[cfg(test)]
mod legacy_credential_tests {
    use super::*;
    // Installation-only legacy routes cannot change credentials behind an explicit role plan.
    #[tokio::test]
    async fn legacy_provider_routes_cannot_bypass_connection_ownership() {
        let (_root, app) = crate::runtime_tests::fixture().await;
        let before = app.store.get("provider_tokens").await.unwrap();
        *app.login.write().await =
            Some(json!({"connection_id":"tenant-connection","status":"pending"}));
        assert!(matches!(
            provider_start(State(app.clone())).await,
            Err(ApiError(StatusCode::CONFLICT, _))
        ));
        assert!(matches!(
            provider_logout(State(app.clone())).await,
            Err(ApiError(StatusCode::CONFLICT, _))
        ));
        assert_eq!(app.store.get("provider_tokens").await.unwrap(), before);
        assert_eq!(
            app.login.read().await.as_ref().unwrap()["connection_id"],
            "tenant-connection"
        );
    }
}

async fn require_agent_operator(app: &App, agent: &str) -> Result<(), ApiError> {
    if !app
        .store
        .agent_authority(app.store.current_user_id(), agent)
        .await
        .is_ok_and(|r| r["can_manage"] == true)
    {
        return Err(ApiError(StatusCode::NOT_FOUND, "Agent not found".into()));
    }
    Ok(())
}

#[cfg(test)]
mod composition_revision_tests {
    use super::*;

    #[test]
    fn stamp_moves_with_each_estimated_input_and_is_stable_otherwise() {
        let visibility = json!({"revision":3});
        let base = composition_revision("catalog-a", &visibility, (2, 100, 9));
        assert_eq!(
            base,
            composition_revision("catalog-a", &visibility, (2, 100, 9))
        );
        for changed in [
            composition_revision("catalog-b", &visibility, (2, 100, 9)),
            composition_revision("catalog-a", &json!({"revision":4}), (2, 100, 9)),
            composition_revision("catalog-a", &visibility, (3, 100, 9)),
            composition_revision("catalog-a", &visibility, (2, 101, 9)),
            composition_revision("catalog-a", &visibility, (2, 100, 10)),
        ] {
            assert_ne!(base, changed);
        }
        assert_eq!(
            composition_revision("c", &json!({}), (0, 0, 0)),
            "c:0:0:0:0"
        );
    }

    /// A tool switched Off (refused by `sent`) adds nothing now, schema or skill, and
    /// keeps the amount it would add once on.
    #[tokio::test]
    async fn composition_counts_an_off_tool_only_in_its_potential() {
        let (_root, app) = crate::runtime_tests::fixture().await;
        let tool_of = |value: &Value, name: &str| {
            value["groups"]
                .as_array()
                .unwrap()
                .iter()
                .flat_map(|group| group["abilities"].as_array().cloned().unwrap_or_default())
                .flat_map(|ability| ability["tools"].as_array().cloned().unwrap_or_default())
                .find(|tool| tool["name"] == name)
                .unwrap()
        };
        let Json(all) =
            agent_context_composition(State(app.clone()), Path("shared_default".into()), |_| true)
                .await
                .unwrap();
        let on = all["groups"]
            .as_array()
            .unwrap()
            .iter()
            .flat_map(|group| group["abilities"].as_array().cloned().unwrap_or_default())
            .flat_map(|ability| ability["tools"].as_array().cloned().unwrap_or_default())
            .find(|tool| tool["schema_now"].as_u64().unwrap_or(0) > 0)
            .expect("a tool is sent");
        let name = on["name"].as_str().unwrap().to_owned();
        let Json(off) =
            agent_context_composition(State(app), Path("shared_default".into()), |tool| {
                tool != name
            })
            .await
            .unwrap();
        let tool = tool_of(&off, &name);
        assert_eq!(tool["schema_now"], 0);
        assert_eq!(tool["skill_now"], 0);
        assert_eq!(tool["schema_potential"], on["schema_potential"]);
        assert_eq!(tool["skill_potential"], on["skill_potential"]);
        assert!(off["tokens"].as_u64().unwrap() < all["tokens"].as_u64().unwrap());
    }
    /// Every level of the estimate adds up: the groups to the chart total, each
    /// group's abilities to the group, and each ability's own, skill and tool
    /// amounts to the ability. An item left out of the prompt is zero now and
    /// still carries the amount it would add once visible.
    #[tokio::test]
    async fn composition_groups_abilities_skills_and_tools_add_up() {
        let (_root, app) = crate::runtime_tests::fixture().await;
        let Json(value) =
            agent_context_composition(State(app.clone()), Path("shared_default".into()), |_| true)
                .await
                .unwrap();
        let count = |value: &Value| value.as_u64().unwrap_or(0);
        let prompt = count(&value["prompt"]["now"]);
        let groups = value["groups"].as_array().unwrap();
        assert!(!groups.is_empty());
        let mut now = 0;
        for group in groups {
            let abilities = group["abilities"].as_array().unwrap();
            assert_eq!(
                abilities
                    .iter()
                    .map(|ability| count(&ability["now"]))
                    .sum::<u64>(),
                count(&group["now"]),
                "group {}",
                group["id"]
            );
            for ability in abilities {
                let skills = ability["skills"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|skill| count(&skill["now"]))
                    .sum::<u64>();
                let tools = ability["tools"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|tool| count(&tool["schema_now"]) + count(&tool["skill_now"]))
                    .sum::<u64>();
                assert_eq!(
                    count(&ability["guidance"]["now"]) + skills + tools,
                    count(&ability["now"]),
                    "ability {}",
                    ability["id"]
                );
                assert!(count(&ability["potential"]) >= count(&ability["now"]));
            }
            now += count(&group["now"]);
        }
        assert_eq!(now + prompt, count(&value["tokens"]));
        assert_eq!(
            count(&value["breakdown"]["system_prompt"]["tokens"]),
            prompt
        );
        assert_eq!(
            count(&value["breakdown"]["skills"]["tokens"])
                + count(&value["breakdown"]["tools"]["tokens"])
                + prompt,
            count(&value["tokens"])
        );
        // Switching a non-base ability off takes its share out of the prompt now and
        // keeps the potential it would add once visible.
        let target = groups
            .iter()
            .flat_map(|group| group["abilities"].as_array().cloned().unwrap_or_default())
            .find(|ability| ability["id"] != "base" && count(&ability["potential"]) > 0)
            .expect("an ability with guidance");
        let id = target["id"].as_str().unwrap().to_owned();
        let mut settings = app.store.agent_abilities().await.unwrap();
        let settings_revision = settings["revision"].as_u64().unwrap();
        for field in ["visibility", "skill_visibility"] {
            if !settings[field].is_object() {
                settings[field] = json!({});
            }
            settings[field][&id] = json!("loaded");
        }
        app.store
            .save_agent_abilities(&settings, settings_revision)
            .await
            .unwrap();
        let ability_value = |value: &Value| -> Value {
            value["groups"]
                .as_array()
                .unwrap()
                .iter()
                .flat_map(|group| group["abilities"].as_array().cloned().unwrap_or_default())
                .find(|ability| ability["id"] == id.as_str())
                .expect("the ability keeps its row")
        };
        let composition = |app: App| async move {
            agent_context_composition(State(app), Path("shared_default".into()), |_| true)
                .await
                .unwrap()
                .0
        };
        let visible = ability_value(&composition(app.clone()).await);
        assert!(
            count(&visible["now"]) > 0,
            "a visible ability adds to the prompt"
        );
        let potential = count(&visible["potential"]);
        assert!(potential >= count(&visible["now"]));
        let mut settings = app.store.agent_abilities().await.unwrap();
        let settings_revision = settings["revision"].as_u64().unwrap();
        settings["visibility"][&id] = json!("off");
        app.store
            .save_agent_abilities(&settings, settings_revision)
            .await
            .unwrap();
        let hidden = ability_value(&composition(app.clone()).await);
        assert_eq!(count(&hidden["now"]), 0, "an off ability adds nothing now");
        assert_eq!(
            count(&hidden["potential"]),
            potential,
            "the potential stays"
        );
    }
}

/// Critical tool guard probe: ask one of a session's agent's models whether `messages` ask for
/// call `tool(arguments)`, exactly as the guard would, and how long it took. Used to compare
/// decision models; nothing is recorded or run. Body: `{"session_id","entry_id","tool",
/// "arguments","messages":[{"label","text"}]}` (at most 32 messages).
pub(crate) async fn guard_probe(State(app): State<App>, Json(body): Json<Value>) -> Api {
    let text = |key: &str| {
        body[key]
            .as_str()
            .filter(|v| !v.is_empty() && v.len() <= 200)
            .ok_or_else(|| ApiError(StatusCode::BAD_REQUEST, format!("{key} is required")))
    };
    let (sid, entry, tool) = (text("session_id")?, text("entry_id")?, text("tool")?);
    let Some(list) = body["messages"].as_array().filter(|m| m.len() <= 32) else {
        return Err(ApiError(
            StatusCode::BAD_REQUEST,
            "messages must be a list of at most 32".into(),
        ));
    };
    let messages = list
        .iter()
        .map(|m| webagent_engine::tools::critical_guard::Message {
            label: m["label"]
                .as_str()
                .unwrap_or_default()
                .chars()
                .take(16)
                .collect(),
            text: m["text"]
                .as_str()
                .unwrap_or_default()
                .chars()
                .take(20_000)
                .collect(),
        })
        .collect();
    let arguments = if body["arguments"].is_object() {
        body["arguments"].clone()
    } else {
        json!({})
    };
    Ok(Json(
        app.engine()
            .guard_probe(sid, entry, tool, &arguments, messages)
            .await?,
    ))
}
