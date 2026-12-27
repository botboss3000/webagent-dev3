//! An agent operator's decision on the fix proposed after a context error: raise the
//! compaction trigger of the model the run was on (its row on the agent's Model page) to the
//! measured minimum. The failed run stays immutable; the decision is its own record, read back
//! onto the run's notice when the session loads.
use super::{bad, conflict, json, now, ApiError, App, Json, StatusCode, Value};
use crate::model_selection::ModelSelectionStoreExt;
use crate::store::StoreRootExt;
use webagent_access_host_storage::AccessRepositoryStore;

type Answer = std::result::Result<Json<Value>, ApiError>;

fn decision_key(rid: &str) -> String {
    format!("context_remedy:{rid}")
}

/// `POST /sessions/{id}/runs/{run}/context-remedy` with `{"decision":"approve"|"deny"}`.
/// Only an operator of the run's agent may decide; approval changes that agent only.
pub(crate) async fn decide(app: App, sid: String, rid: String, body: Value) -> Answer {
    let decision = body["decision"]
        .as_str()
        .filter(|d| matches!(*d, "approve" | "deny"))
        .ok_or_else(|| bad("Decision must be approve or deny"))?
        .to_owned();
    if body.as_object().is_none_or(|fields| fields.len() != 1) {
        return Err(bad("Unknown request field"));
    }
    let not_found = || ApiError(StatusCode::NOT_FOUND, "Run not found".into());
    let run = app.run(&rid).await.map_err(|_| not_found())?;
    if run["session_id"] != sid.as_str() {
        return Err(not_found());
    }
    let remedy = &run["context_remedy"];
    let (Some(agent), Some(entry), Some(to)) = (
        remedy["agent_id"].as_str(),
        remedy["entry_id"].as_str(),
        remedy["to_tokens"]
            .as_u64()
            .and_then(|to| usize::try_from(to).ok()),
    ) else {
        return Err(conflict("This run has no proposed fix"));
    };
    if remedy["kind"] != "raise_compaction_trigger"
        || run["agent_id"].as_str().unwrap_or("shared_default") != agent
    {
        return Err(conflict("This run has no proposed fix"));
    }
    let actor = crate::shared_chat::actor(&app).to_owned();
    // Approval changes the agent's compaction setting for everyone who uses it, not this chat,
    // so only the agent's owner or an appointed administrator of it (`can_manage`) decides.
    // Owning or taking part in the chat grants nothing here.
    if !app
        .store
        .agent_authority(&actor, agent)
        .await
        .is_ok_and(|rights| rights["can_manage"] == true)
    {
        return Err(ApiError(
            StatusCode::FORBIDDEN,
            "Only an agent operator can decide this fix".into(),
        ));
    }
    if app.store.get(&decision_key(&rid)).await?.is_some() {
        return Err(conflict("This fix was already decided"));
    }
    let state = if decision == "approve" {
        let settings = crate::agents_api::agent_compaction(&app, agent).await?;
        app.store
            .models_repository()
            .update_model_compaction(agent, entry, None, &settings, |row, current| {
                webagent_models::compaction::raise_trigger(row, current, to);
            })
            .await
            .map_err(|error| conflict(&error.to_string()))?;
        "approved"
    } else {
        "denied"
    };
    let record = json!({"state":state,"to_tokens":to,"decided_by":actor,"decided_at":now()});
    app.store.put(&decision_key(&rid), &record).await?;
    Ok(Json(record))
}

/// Show each notice's recorded decision instead of the proposal it was published with.
pub(crate) async fn decorate(app: &App, messages: &mut [Value]) -> anyhow::Result<()> {
    for item in messages.iter_mut() {
        if item["role"] != "notice" || !item["content"]["remedy"].is_object() {
            continue;
        }
        let Some(rid) = item["run_id"].as_str() else {
            continue;
        };
        if let Some(decision) = app.store.get(&decision_key(rid)).await? {
            item["content"]["remedy"]["state"] = decision["state"].clone();
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model_selection::ModelSelectionStoreExt;

    /// A failed run of the conversation's agent carrying a proposed trigger raise.
    async fn failed_run(app: &App, sid: &str) -> (String, String) {
        let agent = super::super::session_agent_id(app, sid).await.unwrap();
        let rid = "remedy-run".to_owned();
        app.store
            .put(
                &format!("run:{rid}"),
                &json!({"id":rid,"session_id":sid,"agent_id":agent,"status":"failed",
                    "context_remedy":{"kind":"raise_compaction_trigger","agent_id":agent,
                        "entry_id":standard_entry(app).await,"from_tokens":60000,
                        "to_tokens":70000,"state":"proposed"}}),
            )
            .await
            .unwrap();
        (agent, rid)
    }

    /// The default agent's Standard model, which the failed run was on.
    async fn standard_entry(app: &App) -> String {
        app.store
            .model_catalog_of("admin")
            .await
            .unwrap()
            .agent_models["shared_default"]
            .roles[&webagent_models::model_selection::ModelRole::Standard]
            .entry_id
            .clone()
    }

    /// The Standard model's row with a 60,000-token trigger. The agent sets its own tail, summary
    /// and output sizes, so the app's live defaults do not decide whether a raise fits.
    async fn low_trigger(app: &App, agent: &str) {
        let store = app.store.for_agent(agent).await.unwrap();
        let raw: Vec<u8> = sqlx::query_scalar("SELECT metadata FROM agents WHERE id=?")
            .bind(agent)
            .fetch_one(&store.agent_pool)
            .await
            .unwrap();
        let mut metadata = store.unseal_agent(&raw).unwrap();
        metadata["compaction_thresholds"] = json!({"tail_percent":15,"tail_floor_tokens":8_000,
            "summary_tokens":8_000,"agent_output_tokens":64_000});
        sqlx::query("UPDATE agents SET metadata=? WHERE id=?")
            .bind(store.seal_agent(&metadata).unwrap())
            .bind(agent)
            .execute(&store.agent_pool)
            .await
            .unwrap();
        let mut catalog = app.store.model_catalog_of("admin").await.unwrap();
        let entry = standard_entry(app).await;
        let row = webagent_models::compaction::ModelCompaction {
            trigger_tokens: Some(60_000),
            ..Default::default()
        };
        catalog
            .agent_models
            .get_mut(agent)
            .unwrap()
            .compaction
            .insert(entry, row);
        app.store
            .save_model_catalog(&catalog, catalog.revision)
            .await
            .unwrap();
    }

    /// The Standard model's row as the agent's live roster holds it.
    async fn agent_trigger(app: &App, agent: &str) -> Value {
        let catalog = app.store.model_catalog_of("admin").await.unwrap();
        json!(catalog.agent_models[agent].compaction[&standard_entry(app).await])
    }

    /// Approval raises only that model's trigger, once; a second decision is refused and the
    /// notice shows the recorded state.
    #[tokio::test]
    async fn an_operator_approves_once_and_the_notice_shows_it() {
        let (_root, app) = crate::runtime_tests::fixture().await;
        let sid = crate::runtime_tests::conversation(&app).await;
        let (agent, rid) = failed_run(&app, &sid).await;
        low_trigger(&app, &agent).await;
        let bad_body = decide(
            app.clone(),
            sid.clone(),
            rid.clone(),
            json!({"decision":"maybe"}),
        );
        assert!(bad_body.await.is_err());
        // A manager's draft started from the live roster takes the same change (no 409 later).
        let live = app
            .store
            .model_catalog_of("admin")
            .await
            .unwrap()
            .agent_models[&agent]
            .clone();
        let draft = webagent_models::compaction::ModelDraft {
            roster: live.clone(),
            compaction: webagent_models::compaction::AgentCompaction {
                output_tokens: Some(64_000),
                ..Default::default()
            },
            entries: Default::default(),
            pending_keys: Default::default(),
        };
        app.store
            .models_repository()
            .save_model_draft(&agent, &draft, 0, live.revision)
            .await
            .unwrap()
            .unwrap();
        let answer = decide(
            app.clone(),
            sid.clone(),
            rid.clone(),
            json!({"decision":"approve"}),
        )
        .await
        .unwrap();
        assert_eq!(answer.0["state"], "approved");
        let row = agent_trigger(&app, &agent).await;
        assert_eq!(row["trigger_tokens"].as_u64(), Some(70000));
        let rebased = app
            .store
            .models_repository()
            .model_draft(&agent)
            .await
            .unwrap()
            .unwrap();
        let entry = standard_entry(&app).await;
        assert_eq!(
            rebased.draft.roster.compaction[&entry].trigger_tokens,
            Some(70000)
        );
        assert_eq!(
            rebased.published_revision,
            app.store
                .model_catalog_of("admin")
                .await
                .unwrap()
                .agent_models[&agent]
                .revision
        );
        assert_eq!(rebased.revision, 2);
        let again = decide(
            app.clone(),
            sid.clone(),
            rid.clone(),
            json!({"decision":"deny"}),
        );
        assert!(again.await.is_err());
        let mut messages = vec![json!({"role":"notice","run_id":rid,
            "content":{"status":"failed","remedy":{"state":"proposed"}}})];
        super::decorate(&app, &mut messages).await.unwrap();
        assert_eq!(messages[0]["content"]["remedy"]["state"], "approved");
    }

    /// A new active account, optionally appointed an administrator of the default agent.
    async fn account(app: &App, name: &str, agent_administrator: bool) -> String {
        use webagent_accounts_host::AccountsStore;
        let id = app
            .store
            .create_user_account(name, "fixture-only-password-hash")
            .await
            .unwrap()["user_id"]
            .as_str()
            .unwrap()
            .to_owned();
        app.store
            .update_account_access(&id, 1, crate::access::AccountStatus::Active, "free")
            .await
            .unwrap();
        app.store
            .assign_agent_membership(
                "admin",
                &id,
                "shared_default",
                crate::access::Relationship::Member,
                agent_administrator,
                0,
            )
            .await
            .unwrap();
        id
    }

    /// The chat's app as `actor` reaches it with access `kind`.
    fn as_caller(app: &App, sid: &str, actor: &str, kind: crate::shared_chat::AccessKind) -> App {
        let mut scoped = app.clone();
        scoped.chat_actor = Some(actor.to_owned());
        scoped.chat_access = Some(crate::shared_chat::SessionAccess {
            actor_id: actor.to_owned(),
            owner_id: app.store.current_user_id().to_owned(),
            session_id: sid.to_owned(),
            agent_id: "shared_default".into(),
            kind,
            viewer: webagent_chat::controls::Viewer::level("operator"),
            history: webagent_access::chat_people::HistoryFrom::Whole,
        });
        scoped
    }

    /// Only `can_manage` on the agent decides: its owner and an appointed administrator may;
    /// the chat's owner without agent rights and an unrelated user are refused.
    #[tokio::test]
    async fn only_the_agents_operators_decide() {
        use crate::shared_chat::AccessKind;
        let (_root, app) = crate::runtime_tests::fixture().await;
        let sid = crate::runtime_tests::conversation(&app).await;
        let (_agent, rid) = failed_run(&app, &sid).await;
        let chat_owner = account(&app, "remedy_chat_owner", false).await;
        let appointed = account(&app, "remedy_appointed", true).await;
        let forbidden = |result: &Answer| matches!(result, Err(ApiError(StatusCode::FORBIDDEN, _)));
        let deny = || json!({"decision":"deny"});
        let owner_of_chat = as_caller(&app, &sid, &chat_owner, AccessKind::Owner);
        let refused = decide(owner_of_chat, sid.clone(), rid.clone(), deny()).await;
        assert!(forbidden(&refused), "a chat owner without agent rights");
        let unrelated = as_caller(&app, &sid, "remedy-unrelated", AccessKind::Participant);
        let refused = decide(unrelated, sid.clone(), rid.clone(), deny()).await;
        assert!(forbidden(&refused), "an unrelated user");
        assert!(app.store.get(&decision_key(&rid)).await.unwrap().is_none());
        let admin = as_caller(&app, &sid, &appointed, AccessKind::Participant);
        let answer = decide(admin, sid.clone(), rid.clone(), deny())
            .await
            .unwrap();
        assert_eq!(answer.0["decided_by"], appointed.as_str());
        // A second failed run with the same proposal, for the agent's owner (`admin`).
        let mut second = app.run(&rid).await.unwrap();
        second["id"] = json!("remedy-run-2");
        app.store.put("run:remedy-run-2", &second).await.unwrap();
        let agent_owner = as_caller(&app, &sid, "admin", AccessKind::Participant);
        let answer = decide(agent_owner, sid, "remedy-run-2".into(), deny())
            .await
            .unwrap();
        assert_eq!(answer.0["decided_by"], "admin");
    }

    /// A denial changes no setting, and a run from another conversation is not found.
    #[tokio::test]
    async fn a_denial_leaves_the_agent_unchanged() {
        let (_root, app) = crate::runtime_tests::fixture().await;
        let sid = crate::runtime_tests::conversation(&app).await;
        let (agent, rid) = failed_run(&app, &sid).await;
        low_trigger(&app, &agent).await;
        let elsewhere = decide(
            app.clone(),
            "other".into(),
            rid.clone(),
            json!({"decision":"deny"}),
        );
        assert!(elsewhere.await.is_err());
        let answer = decide(app.clone(), sid, rid, json!({"decision":"deny"}))
            .await
            .unwrap();
        assert_eq!(answer.0["state"], "denied");
        assert_eq!(agent_trigger(&app, &agent).await["trigger_tokens"], 60000);
    }
}
