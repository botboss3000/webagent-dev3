//! The model methods of the application handle (root split M1): the selected agent model, the
//! pinned model plan, per-run candidate authorization and credentials, backup policy and the
//! module-binding fence they run. Static dispatch only: `ModelsAppExt` is implemented for the
//! concrete `App` here, and each async method is a `webagent_boundary` future, so with
//! `dev-boundaries` its body compiles once, in this crate (stable releases inline it as before).
use anyhow::{anyhow, Result};
use serde_json::Value;
use std::future::Future;
use webagent_app_chat_access as shared_chat;
use webagent_app_chat_access::outside;
use webagent_app_state::App;
use webagent_models::model_selection::{Candidate, SelectionPlan};
use webagent_models::provider::ProviderSelection;
use webagent_store_host::main_notes::MainNotesStoreExt;
use webagent_store_host::store::StoreExt;
use webagent_store_host::Store;

/// The model a new agent starts with.
pub const DEFAULT_AGENT_MODEL: &str = "gpt-6-luna";

/// A fixed, content-free label for why pinned-model authorization failed (logs only).
pub fn bounded_model_authorization_failure_stage(error: &anyhow::Error) -> &'static str {
    if error.downcast_ref::<serde_json::Error>().is_some()
        || error.chain().any(|cause| cause.is::<serde_json::Error>())
    {
        return "plan_decode";
    }
    if error.downcast_ref::<sqlx::Error>().is_some()
        || error.chain().any(|cause| cause.is::<sqlx::Error>())
        || error.downcast_ref::<std::io::Error>().is_some()
        || error.chain().any(|cause| cause.is::<std::io::Error>())
    {
        return "storage";
    }
    const KNOWN: &[(&str, &str)] = &[
        (
            "Legacy run has no pinned role; start a new message after choosing a Text model",
            "plan_missing",
        ),
        ("Invalid pinned model plan identity", "plan_identity"),
        ("Candidate missing", "candidate_missing"),
        ("Selection candidates exhausted", "candidate_missing"),
        ("Model entry removed", "candidate_missing"),
        ("Model connection removed", "candidate_missing"),
        (
            "Pinned model is no longer available to this caller",
            "model_grant",
        ),
        ("Model grant revoked", "model_grant"),
        ("Candidate grant revoked", "candidate_grant"),
        (
            "Pinned model candidate is no longer authorized",
            "candidate_grant",
        ),
        ("Model candidate is not authorized", "candidate_grant"),
        ("Platform provenance removed", "platform"),
        ("Platform provenance changed", "platform"),
        ("Platform provenance missing from plan", "platform"),
        ("Published model lacks role capability", "platform"),
        (
            "Selected model connection is unavailable",
            "candidate_grant",
        ),
        ("Agent model roster required", "candidate_grant"),
        ("Invalid agent model roster", "candidate_grant"),
        ("Invalid model aliases", "candidate_grant"),
        ("Text model required", "model_grant"),
        ("Image model required", "model_grant"),
        ("System model required", "model_grant"),
        ("Voice model required", "model_grant"),
        ("Decision model required", "model_grant"),
        ("BYO model outside tier", "model_grant"),
        ("Adopted platform transport changed", "platform"),
        ("Selected model is outside agent roster", "candidate_grant"),
        ("Role entry missing", "candidate_grant"),
        ("Model connection missing", "candidate_grant"),
        (
            "Role model is incompatible or not authorized",
            "candidate_grant",
        ),
        ("Account not found", "account"),
        ("Account identity conflict", "account"),
        ("Invalid access identity", "account"),
        ("Guest access is not enabled", "account"),
        ("Entitlement tier not found", "tier"),
        ("Tier identity conflict", "tier"),
        ("Invalid entitlement tier", "tier"),
        ("Invalid entitlement grant", "tier"),
        ("Membership identity or revision conflict", "membership"),
        ("Membership capability level is missing", "membership"),
        ("Agent directory entry missing", "agent_owner"),
        ("Agent owner conflict", "agent_owner"),
        ("Invalid agent metadata", "agent_owner"),
    ];
    for cause in error.chain() {
        // Compare only exact internal messages; never return or log message text.
        let message = cause.to_string();
        if let Some((_, stage)) = KNOWN.iter().find(|(known, _)| *known == message.as_str()) {
            return stage;
        }
    }
    "unknown"
}

/// The live conversation authority the Models runtime rechecks for a pinned run.
pub struct ModelSessionAuthority<'a>(pub &'a Store);
impl webagent_models::runtime::SessionAuthority for ModelSessionAuthority<'_> {
    fn live_access<'a>(
        &'a self,
        user: &'a str,
        session: &'a str,
        agent: &'a str,
    ) -> impl Future<Output = Result<webagent_access::authority::LiveAccess>> + Send + 'a {
        shared_chat::live_access(self.0, user, session, agent)
    }
}

/// Whether a run's module binding (automation or installed package) is still the enabled,
/// same-generation one it was admitted under. Unbound runs pass.
pub fn binding_valid_store<'a>(
    store: &'a Store,
    run: &'a Value,
) -> impl Future<Output = bool> + Send + 'a {
    webagent_boundary::future(async move { binding_valid_body(store, run).await.unwrap_or(false) })
}
/// [`binding_valid_store`], keeping a failed read apart from a revoked binding.
pub fn binding_checked<'a>(
    store: &'a Store,
    run: &'a Value,
) -> impl Future<Output = Result<bool>> + Send + 'a {
    webagent_boundary::future(binding_valid_body(store, run))
}
async fn binding_valid_body(store: &Store, run: &Value) -> Result<bool> {
    let binding = &run["module_binding"];
    if binding.is_null() {
        return Ok(true);
    }
    if binding["id"] == "automation" {
        let aid = binding["automation_id"].as_str().unwrap_or("");
        if aid.starts_with("main-notes-review-") || aid.starts_with("main-notes-action-") {
            let Some(agent) = run["agent_id"].as_str() else {
                return Ok(false);
            };
            if !store.main_notes_ability_on(agent).await? {
                return Ok(false);
            }
            let store = store.for_agent(agent).await?;
            let notes = store.main_chat_state().await?;
            if notes["session_id"] != run["session_id"] {
                return Ok(false);
            }
            if notes["settings"]["enabled"] != true {
                return Ok(false);
            }
            if aid.starts_with("main-notes-action-") {
                let definition =
                    store.module_state("automation").await?["state"]["definitions"][aid].clone();
                let current =
                    webagent_chat::main_chat::scheduled_entry_current(&notes, aid, &definition);
                // A completed action may publish its final model reply. A further
                // tool dispatch has a pending call and still fails this live fence.
                if !current && !(run["phase"] == "model" && run["pending"].is_null()) {
                    return Ok(false);
                }
            }
        }
    }
    let Some(id) = binding["id"].as_str() else {
        return Ok(false);
    };
    Ok(
        webagent_extensions_registry::generation(id).is_ok_and(|g| binding["generation"] == g)
            && store
                .get(&format!("module_install:{id}"))
                .await?
                .is_some_and(|v| v["enabled"] == true && v["generation"] == binding["generation"]),
    )
}

/// Model methods of `App`.
pub trait ModelsAppExt {
    /// The agent's selected model.
    fn selection(&self) -> impl Future<Output = Result<ProviderSelection>> + Send + '_;
    /// Rehydrate published platform metadata at admission, then freeze it for this run.
    fn pin_model_plan<'a>(
        &'a self,
        plan: &'a mut SelectionPlan,
    ) -> impl Future<Output = Result<()>> + Send + 'a;
    /// Whether the run's pinned model is still authorized (failures are logged by stage).
    fn run_model_authorized<'a>(&'a self, run: &'a Value)
        -> impl Future<Output = bool> + Send + 'a;
    /// The run's pinned candidate, after the module-binding fence.
    fn run_candidate<'a>(
        &'a self,
        run: &'a Value,
    ) -> impl Future<Output = Result<Option<Candidate>>> + Send + 'a;
    /// Credentials for one call of the run's selection, after the module-binding fence.
    fn tokens_for<'a>(
        &'a self,
        selection: &'a ProviderSelection,
        run: &'a Value,
    ) -> impl Future<Output = Result<Value>> + Send + 'a;
    /// An agent's effective model backup policy (app file with the agent's overlay).
    fn backup_policy<'a>(
        &'a self,
        agent: &'a str,
    ) -> impl Future<Output = webagent_models::backup_policy::BackupPolicy> + Send + 'a;
    /// The Models runtime over this app's store, transport and login state.
    fn models_runtime(&self) -> webagent_models::runtime::Runtime<'_, Store>;
}
impl ModelsAppExt for App {
    fn selection(&self) -> impl Future<Output = Result<ProviderSelection>> + Send + '_ {
        webagent_boundary::future(selection(self))
    }
    fn pin_model_plan<'a>(
        &'a self,
        plan: &'a mut SelectionPlan,
    ) -> impl Future<Output = Result<()>> + Send + 'a {
        webagent_boundary::future(pin_model_plan(self, plan))
    }
    fn run_model_authorized<'a>(
        &'a self,
        run: &'a Value,
    ) -> impl Future<Output = bool> + Send + 'a {
        webagent_boundary::future(run_model_authorized(self, run))
    }
    fn run_candidate<'a>(
        &'a self,
        run: &'a Value,
    ) -> impl Future<Output = Result<Option<Candidate>>> + Send + 'a {
        webagent_boundary::future(run_candidate(self, run))
    }
    fn tokens_for<'a>(
        &'a self,
        selection: &'a ProviderSelection,
        run: &'a Value,
    ) -> impl Future<Output = Result<Value>> + Send + 'a {
        webagent_boundary::future(tokens_for(self, selection, run))
    }
    fn backup_policy<'a>(
        &'a self,
        agent: &'a str,
    ) -> impl Future<Output = webagent_models::backup_policy::BackupPolicy> + Send + 'a {
        webagent_boundary::future(backup_policy(self, agent))
    }
    fn models_runtime(&self) -> webagent_models::runtime::Runtime<'_, Store> {
        webagent_models::runtime::Runtime::new(
            self.store.models_repository(),
            self.provider.transport(),
            &self.gate,
            &self.refresh,
            &self.login,
            &self.stop,
        )
    }
}
async fn selection(app: &App) -> Result<ProviderSelection> {
    let value = app.store.agent_model().await?;
    ProviderSelection::parse(&value, DEFAULT_AGENT_MODEL)
}
async fn pin_model_plan(app: &App, plan: &mut SelectionPlan) -> Result<()> {
    app.models_runtime()
        .pin_model_plan(
            plan,
            shared_chat::actor(app),
            app.chat_access.as_ref().map(|a| a.session_id.as_str()),
            &ModelSessionAuthority(&app.store),
        )
        .await
}
async fn run_model_authorized(app: &App, run: &Value) -> bool {
    // As in the engine's `run_model_grant`: an outside agent's run is asked about first, and a
    // direct call has no model to authorize.
    if outside::started(run) {
        match shared_chat::outside_allowed(&app.store, run).await {
            Ok(true) if outside::call(run) => return true,
            Ok(true) => {}
            Ok(false) => return false,
            Err(error) => {
                tracing::warn!(
                    run_id = run["id"].as_str().unwrap_or("unknown"),
                    %error,
                    "Outside agent check failed"
                );
                return false;
            }
        }
    }
    match run_candidate(app, run).await {
        Ok(_) => true,
        Err(error) => {
            tracing::warn!(
                run_id = run["id"].as_str().unwrap_or("unknown"),
                stage = bounded_model_authorization_failure_stage(&error),
                "Pinned model authorization failed"
            );
            false
        }
    }
}
async fn run_candidate(app: &App, run: &Value) -> Result<Option<Candidate>> {
    if !binding_valid_body(&app.store, run).await? {
        return Err(anyhow!("Module admission revoked"));
    }
    app.models_runtime()
        .run_candidate(run, &ModelSessionAuthority(&app.store))
        .await
}
async fn tokens_for(app: &App, selection: &ProviderSelection, run: &Value) -> Result<Value> {
    if !binding_valid_body(&app.store, run).await? {
        return Err(anyhow!("Module admission revoked"));
    }
    app.models_runtime()
        .tokens_for(selection, run, &ModelSessionAuthority(&app.store))
        .await
}
async fn backup_policy(app: &App, agent: &str) -> webagent_models::backup_policy::BackupPolicy {
    app.models_runtime().backup_policy(agent).await
}

#[cfg(test)]
mod model_authorization_stage_tests {
    use super::*;
    #[test]
    fn model_authorization_failure_stage_is_bounded_and_content_free() {
        let malformed: serde_json::Error = serde_json::from_str::<Value>("{").unwrap_err();
        assert_eq!(
            bounded_model_authorization_failure_stage(&anyhow::Error::new(malformed)),
            "plan_decode"
        );
        assert_eq!(
            bounded_model_authorization_failure_stage(&anyhow::Error::new(
                sqlx::Error::RowNotFound
            )),
            "storage"
        );
        assert_eq!(
            bounded_model_authorization_failure_stage(&anyhow::anyhow!("BYO model outside tier")),
            "model_grant"
        );
        assert_eq!(
            bounded_model_authorization_failure_stage(&anyhow::anyhow!(
                "Role model is incompatible or not authorized"
            )),
            "candidate_grant"
        );
        assert_eq!(
            bounded_model_authorization_failure_stage(&anyhow::anyhow!("Agent owner conflict")),
            "agent_owner"
        );
        let hostile = anyhow::anyhow!("account secret: bearer-token and private model label");
        assert_eq!(
            bounded_model_authorization_failure_stage(&hostile),
            "unknown"
        );
    }
}
