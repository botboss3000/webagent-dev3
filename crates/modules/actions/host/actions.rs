//! Root adapters for the Actions ledger: App/Store glue, run-scoped ledgers and the Engine
//! `Actions` port. Intent identity, outcome rules and the record repository live in
//! `webagent_actions`; model certainty cannot establish new intent.
use crate::EngineAppExt;
use crate::{access, tools, App, Store};
use anyhow::{anyhow, bail, Result};
use serde_json::Value;
use webagent_abilities::tool_definitions::{self, Window};
use webagent_actions::intent::{self, field, valid_id};
use webagent_actions::outcome;
pub(crate) use webagent_actions::{response, strip, summary, Protection};
use webagent_actions_host_storage::ActionStore;

use crate::store::StoreRootExt;
/// Whether the ledger handles `name` (the native catalog crate decides it for schemas too).
pub(crate) use webagent_native_catalog::actions_supported as supported;

/// Whether repeat protection is on for `name` when no setting chooses otherwise.
pub(crate) use webagent_native_catalog::actions_default_on as default_on;

async fn ledger(app: &App, run: &Value) -> Result<Store> {
    ledger_on(&app.store, run).await
}
#[cfg(test)]
pub(crate) async fn preflight(
    app: &App,
    run: &mut Value,
    name: &str,
    args: &Value,
    visibility: &Value,
) -> Result<Option<Value>> {
    preflight_on(&app.store, run, name, args, visibility).await
}
#[cfg(test)]
pub(crate) async fn claim(app: &App, run: &Value, pending: &Value) -> Result<Option<Value>> {
    claim_on(&app.store, run, pending).await
}
#[cfg(test)]
pub(crate) async fn finish(
    app: &App,
    run: &Value,
    action: &Value,
    result: &Result<Value>,
) -> Result<Value> {
    finish_on(&app.store, run, action, result).await
}
/// [`reconcile_on`] on the App store.
pub(crate) async fn reconcile(app: &App, run: &Value, action: &Value) -> Result<Option<Value>> {
    reconcile_on(&app.store, run, action).await
}
/// Status of action `id` for the run's requester, reconciled when unsettled; `null` when it
/// is absent, foreign or its tool is no longer allowed in this session.
pub(crate) async fn lookup(app: &App, run: &Value, id: &str) -> Result<Value> {
    if !valid_id(id) {
        bail!("Invalid action ID");
    }
    let store = ledger(app, run).await?;
    let Some(action) = store.action_get(id).await? else {
        return Ok(Value::Null);
    };
    let agent = run["agent_id"].as_str().unwrap_or("shared_default");
    if !outcome::owned_by(&action, store.current_user_id(), agent) {
        return Ok(Value::Null);
    }
    let sid = run["session_id"]
        .as_str()
        .ok_or_else(|| anyhow!("Missing session"))?;
    let (_, visibility, state) = crate::ability_controls(app, sid).await?;
    let access =
        crate::shared_chat::live_access(&app.store, store.current_user_id(), sid, agent).await?;
    let name = action["tool"].as_str().unwrap_or("");
    if !access.admitted()
        || crate::live_tool_decision(
            app,
            &access,
            name,
            &visibility,
            &state,
            &run["loaded_abilities"],
        )
        .permission
            == access::Permission::Off
    {
        return Ok(Value::Null);
    }
    let action = if outcome::unsettled(&action) {
        reconcile(app, run, &action).await?.unwrap_or(action)
    } else {
        action
    };
    Ok(response(&action))
}
/// Engine-projected statuses of the run's agent actions.
pub(crate) async fn statuses(app: &App, run: &Value) -> Result<Vec<Value>> {
    app.engine().action_statuses(run).await
}

#[cfg(test)]
pub(crate) async fn test_purchase(
    app: &App,
    run: &Value,
    action: &Value,
    args: &Value,
) -> Result<Value> {
    use serde_json::json;
    if args["simulate"] == "fail_before_effect" && action["attempt"] == 1 {
        return Ok(json!({"status":"denied","output":"Provider confirmed no purchase occurred"}));
    }
    let key = action["provider_key"]
        .as_str()
        .ok_or_else(|| anyhow!("Missing trusted provider key"))?;
    let result = json!({"status":"success","output":{"approved_for":run["requester_user_id"],"item":args["item"]},
        "receipt":{"external_id":format!("purchase-{}",webagent_configuration::digest(&json!(key))),"idempotency_key":key}});
    let saved = app.store.test_provider_purchase(key, &result).await?;
    if matches!(
        args["simulate"].as_str(),
        Some("timeout_after_effect" | "unverifiable")
    ) {
        return Ok(json!({"status":"timeout","uncertain":true}));
    }
    Ok(saved)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::session_agent_abilities;
    use serde_json::json;
    async fn prepared(app: &App, id: &str, args: Value) -> (Value, Value) {
        let sid = crate::runtime_tests::conversation(app).await;
        crate::runtime_tests::activate_codebase(app, &sid).await;
        let rid = crate::runtime_tests::queued(app, &sid).await;
        let mut run = app.run(&rid).await.unwrap();
        run["requester_user_id"] = json!(app.store.current_user_id());
        run["pending"] = json!({"id":id});
        let visibility = session_agent_abilities(app, &sid).await.unwrap();
        assert!(
            preflight(app, &mut run, "test_owner_purchase", &args, &visibility)
                .await
                .unwrap()
                .is_none()
        );
        let action = claim(app, &run, &run["pending"]).await.unwrap().unwrap()["action"].clone();
        (run, action)
    }
    #[tokio::test]
    async fn timeout_restart_and_provider_reconciliation_replay_one_effect() {
        let (_root, app) = crate::runtime_tests::fixture().await;
        let args = json!({"item":"book","simulate":"timeout_after_effect","_action":{"id":"purchase-one"}});
        let (run, action) = prepared(&app, "purchase-pending", args.clone()).await;
        let result = test_purchase(&app, &run, &action, &strip(&args)).await;
        assert_eq!(
            finish(&app, &run, &action, &result).await.unwrap()["action"]["state"],
            "uncertain"
        );
        assert_eq!(app.store.test_provider_effect_count().await.unwrap(), 1);
        // Reopening the user store simulates restart without retained conversation context.
        let mut restarted = app.clone();
        restarted.store = Store::open(_root.path()).await.unwrap();
        let resolved = reconcile(
            &restarted,
            &run,
            &restarted
                .store
                .action_get("purchase-one")
                .await
                .unwrap()
                .unwrap(),
        )
        .await
        .unwrap()
        .unwrap();
        let replay = response(&resolved);
        assert_eq!(replay["action"]["state"], "completed");
        assert_eq!(replay["receipt"]["idempotency_key"], action["provider_key"]);
        assert_eq!(
            restarted.store.test_provider_effect_count().await.unwrap(),
            1
        );
    }
    #[tokio::test]
    async fn unavailable_reconciliation_never_reclaims_and_safe_failure_reuses_provider_key() {
        let (_root, app) = crate::runtime_tests::fixture().await;
        let args =
            json!({"item":"unknown","simulate":"unverifiable","_action":{"id":"unknown-action"}});
        let (run, action) = prepared(&app, "unknown-pending", args.clone()).await;
        let result = test_purchase(&app, &run, &action, &strip(&args)).await;
        finish(&app, &run, &action, &result).await.unwrap();
        let saved = app
            .store
            .action_get("unknown-action")
            .await
            .unwrap()
            .unwrap();
        assert!(reconcile(&app, &run, &saved).await.unwrap().is_none());
        // The session is told once, and the owner can then settle it from the panel.
        let notices = app.store.list("background_notice:").await.unwrap();
        assert_eq!(
            notices
                .iter()
                .filter(|n| n["source"] == "action"
                    && n["task_id"] == "unknown-action"
                    && n["run_id"] == run["id"])
                .count(),
            1
        );
        let sid = saved["session_id"].as_str().unwrap();
        assert_eq!(
            panel_list(&app.store, Some(sid), None).await.unwrap()[0]["state"],
            "uncertain"
        );
        // The audit views read every user's ledger; an administrator settles it as the owner's.
        let agent = saved["agent_id"].as_str().unwrap();
        let audit = audit_list(&app.store, Some(agent)).await.unwrap();
        let row = audit.iter().find(|a| a["id"] == "unknown-action").unwrap();
        assert_eq!(row["requester"], saved["requester"]);
        assert!(audit_list(&app.store, Some("no_such_agent"))
            .await
            .unwrap()
            .is_empty());
        assert_eq!(
            app.store
                .action_claim("unknown-action", true)
                .await
                .unwrap()["claimed"],
            false
        );
        let args =
            json!({"item":"safe","simulate":"fail_before_effect","_action":{"id":"safe-action"}});
        let (run, first) = prepared(&app, "safe-pending", args.clone()).await;
        let result = test_purchase(&app, &run, &first, &strip(&args)).await;
        assert_eq!(
            finish(&app, &run, &first, &result).await.unwrap()["action"]["state"],
            "confirmed_failed"
        );
        let next = app.store.action_claim("safe-action", true).await.unwrap()["action"].clone();
        assert_eq!(next["provider_key"], first["provider_key"]);
        let result = test_purchase(&app, &run, &next, &strip(&args)).await;
        assert_eq!(
            finish(&app, &run, &next, &result).await.unwrap()["action"]["state"],
            "completed"
        );
        assert_eq!(app.store.test_provider_effect_count().await.unwrap(), 2);
        // An administrator settles the still-uncertain action as its owner's.
        let owner = saved["requester"].as_str().unwrap();
        let settled = audit_resolve(&app.store, owner, "unknown-action", "confirmed_failed")
            .await
            .unwrap()
            .unwrap();
        assert_eq!(settled["state"], "confirmed_failed");
    }
    #[tokio::test]
    async fn configuration_off_cannot_bypass_existing_uncertain_intent() {
        let (_root, app) = crate::runtime_tests::fixture().await;
        let args = json!({"item":"held","simulate":"unverifiable","_action":{"id":"held-action"}});
        let (mut run, action) = prepared(&app, "held-pending", args.clone()).await;
        finish(&app, &run, &action, &Ok(json!({"status":"timeout"})))
            .await
            .unwrap();
        let visibility = json!({"tool_execution":{"test_owner_purchase":{"mode":"foreground","max_concurrency":1,"duplicate_protection":"off"}}});
        run["pending"] = json!({"id":"new-pending"});
        let result = preflight(
            &app,
            &mut run,
            "test_owner_purchase",
            &json!({"item":"held","simulate":"unverifiable"}),
            &visibility,
        )
        .await
        .unwrap()
        .unwrap();
        assert_eq!(result["action"]["id"], "held-action");
        assert_eq!(result["action"]["state"], "uncertain");
        run["pending"] = json!({"id":"unprotected"});
        assert!(preflight(
            &app,
            &mut run,
            "test_owner_purchase",
            &json!({"item":"different"}),
            &visibility
        )
        .await
        .unwrap()
        .is_none());
        assert!(run["pending"]["action_id"].is_null());
    }
}

// The ledger operations on a store and the Engine `Actions` port live with the storage core.
pub(crate) use webagent_store_host::actions_ledger::*;
