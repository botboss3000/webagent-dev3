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
                .filter(|n| n["source"] == "action" && n["task_id"] == "unknown-action")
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

async fn ledger_on(base: &Store, run: &Value) -> Result<Store> {
    let requester = run["requester_user_id"]
        .as_str()
        .unwrap_or(base.current_user_id());
    if requester == base.current_user_id() {
        Ok(base.clone())
    } else {
        base.for_user(requester).await
    }
}

/// Propose the call's action; `None` when the tool is unprotected or protection is off for
/// a new intent. Returns the ledger's `{kind, action}` decision.
pub(crate) async fn prepare_on(
    base: &Store,
    run: &Value,
    name: &str,
    args: &Value,
    pending_id: &str,
    visibility: &Value,
) -> Result<Option<Value>> {
    if !supported(name) {
        if args.get("_action").is_some() {
            bail!("Tool does not support action metadata");
        }
        return Ok(None);
    }
    let store = ledger_on(base, run).await?;
    let clean = strip(args);
    let meta = intent::metadata(args)?;
    let id = intent::action_id(meta.as_ref(), pending_id);
    // Existing IDs remain authoritative even after configuration is switched off.
    let existing = store.action_get(&id).await?;
    let settings = crate::tool_execution::resolve(visibility, name)?;

    let sid = run["session_id"]
        .as_str()
        .ok_or_else(|| anyhow!("Missing action session"))?;
    let rid = run["id"]
        .as_str()
        .ok_or_else(|| anyhow!("Missing action run"))?;
    let agent = run["agent_id"].as_str().unwrap_or("shared_default");
    let origin = base.action_origin(sid, rid).await?;
    let candidate = intent::candidate(intent::Candidate {
        id: &id,
        requester: store.current_user_id(),
        tool: name,
        agent,
        session_id: sid,
        run_id: rid,
        origin,
        arguments: &clean,
        pending_id,
        created_at: crate::now(),
    });
    let mut candidate = candidate;
    if let Some(definition) = tool_definitions::get(name) {
        let resource = field(&candidate, "resource")?.to_owned();
        let protection = definition
            .duplicate_protection
            .as_ref()
            .filter(|_| settings.duplicate_protection != Some(Protection::Off));
        if protection.is_none() && !definition.critical {
            return Ok(None);
        }
        let base = protection.map_or_else(
            || intent::intent_key(name, &clean),
            |p| intent::declared_key(name, &p.key, &clean),
        );
        // A critical call without protection is recorded under a key no other call shares.
        let key = match protection.map(|p| p.window) {
            None => intent::scoped_key(&base, &format!("call:{pending_id}")),
            Some(Window::Forever) => base.clone(),
            Some(Window::Session) => intent::scoped_key(&base, &format!("session:{sid}")),
            Some(Window::Seconds(seconds)) => {
                let now = crate::now();
                let slot = now / seconds;
                let previous =
                    intent::scoped_key(&base, &format!("slot:{}", slot.saturating_sub(1)));
                let recent = store
                    .action_match(&resource, &previous)
                    .await?
                    .is_some_and(|old| {
                        now.saturating_sub(old["created_at"].as_u64().unwrap_or(0)) < seconds
                    });
                if recent {
                    previous
                } else {
                    intent::scoped_key(&base, &format!("slot:{slot}"))
                }
            }
            Some(Window::Consecutive) => {
                let latest = store.action_list(&resource).await?.into_iter().next();
                match latest.filter(|old| old["intent_base"] == base.as_str()) {
                    Some(old) => field(&old, "intent_key")?.to_owned(),
                    None => intent::scoped_key(&base, &format!("after:{pending_id}")),
                }
            }
        };
        candidate["intent_base"] = base.into();
        candidate["intent_key"] = key.into();
        candidate["critical"] = definition.critical.into();
    } else if settings.duplicate_protection == Some(Protection::Off)
        && existing.is_none()
        && store
            .action_match(
                field(&candidate, "resource")?,
                field(&candidate, "intent_key")?,
            )
            .await?
            .is_none()
    {
        return Ok(None);
    }
    // The critical tool guard's verdict for this call, when it ran: its linked message
    // replaces the cited or inferred link.
    let guard = &run["pending"]["guard"];
    let (link, requests) = base
        .action_requests(sid, &candidate["origin"], guard["message"].as_str())
        .await?;
    candidate["request_link"] = link.into();
    candidate["requests"] = requests.into();
    if guard.is_object() {
        candidate["guard"] = serde_json::json!({"verdict":guard["verdict"],
            "confidence":guard["confidence"],"message":guard["message"],"model":guard["model"],
            "mode":guard["mode"],"passed":guard["passed"],"error":guard["error"]});
    }
    Ok(Some(
        store
            .action_prepare(
                &candidate,
                meta.as_ref().and_then(|m| m.separate_from.as_deref()),
            )
            .await?,
    ))
}

/// Prepare, reconcile an unsettled match and bind the action to the pending call. Returns the
/// tool result when the call must not execute.
pub(crate) async fn preflight_on(
    base: &Store,
    run: &mut Value,
    name: &str,
    args: &Value,
    visibility: &Value,
) -> Result<Option<Value>> {
    let pid = outcome::pending_id(run);
    let Some(mut prepared) = prepare_on(base, run, name, args, &pid, visibility).await? else {
        return Ok(None);
    };
    if outcome::unsettled(&prepared["action"]) {
        if let Some(resolved) = reconcile_on(base, run, &prepared["action"]).await? {
            prepared["action"] = resolved;
        }
    }
    Ok(outcome::admit(run, &prepared, args))
}

/// Claim the pending call's bound action for one attempt; `None` when it has none.
pub(crate) async fn claim_on(base: &Store, run: &Value, pending: &Value) -> Result<Option<Value>> {
    let Some(id) = pending["action_id"].as_str() else {
        return Ok(None);
    };
    let store = ledger_on(base, run).await?;
    Ok(Some(
        store
            .action_claim(id, pending["human_approved"] == true)
            .await?,
    ))
}

/// Record an attempt's outcome and return the tool result the model sees.
pub(crate) async fn finish_on(
    base: &Store,
    run: &Value,
    action: &Value,
    result: &Result<Value>,
) -> Result<Value> {
    let store = ledger_on(base, run).await?;
    let settled = outcome::outcome(result);
    let receipt = if outcome::uses_agent_receipt(settled.state, action) {
        base.action_agent_receipt(
            action["agent_id"].as_str().unwrap_or("shared_default"),
            action["tool"].as_str().unwrap_or(""),
            action["pending_id"].as_str().unwrap_or(""),
        )
        .await?
        .unwrap_or(Value::Null)
    } else {
        settled.value["receipt"].clone()
    };
    let changed = store
        .action_finish(
            field(action, "id")?,
            field(action, "claim")?,
            settled.state,
            &settled.value,
            &receipt,
            settled.retry_safe,
        )
        .await?;
    let saved = store
        .action_get(field(action, "id")?)
        .await?
        .ok_or_else(|| anyhow!("Missing action outcome"))?;
    if changed && saved["state"] == "uncertain" {
        notify_uncertain(&store, &saved).await?;
    }
    Ok(outcome::finished(changed, &saved, settled))
}

/// Settle an unsettled action from a native receipt without executing again; `None` when
/// no receipt proves success.
pub(crate) async fn reconcile_on(
    base: &Store,
    run: &Value,
    action: &Value,
) -> Result<Option<Value>> {
    let name = action["tool"].as_str().unwrap_or("");
    #[cfg(test)]
    if name == "test_owner_purchase" {
        if action["arguments"]["simulate"] == "unverifiable" {
            return Ok(None);
        }
        let Some(result) = base
            .test_provider_lookup(field(action, "provider_key")?)
            .await?
        else {
            return Ok(None);
        };
        let store = ledger_on(base, run).await?;
        store
            .action_finish(
                field(action, "id")?,
                action["claim"].as_str().unwrap_or(""),
                "completed",
                &result,
                &result["receipt"],
                false,
            )
            .await?;
        return store.action_get(field(action, "id")?).await;
    }
    let Some(receipt) = base
        .action_agent_receipt(
            action["agent_id"].as_str().unwrap_or("shared_default"),
            name,
            action["pending_id"].as_str().unwrap_or(""),
        )
        .await?
    else {
        return Ok(None);
    };
    let Some(result) = outcome::confirmed_result(name, action, &receipt)? else {
        return Ok(None);
    };
    let store = ledger_on(base, run).await?;
    store
        .action_finish(
            field(action, "id")?,
            action["claim"].as_str().unwrap_or(""),
            "completed",
            result,
            &receipt,
            false,
        )
        .await?;
    store.action_get(field(action, "id")?).await
}

/// Mark the pending call's still-prepared action as never dispatched.
pub(crate) async fn not_dispatched_on(base: &Store, run: &Value, pending: &Value) -> Result<()> {
    if let Some(id) = pending["action_id"].as_str() {
        ledger_on(base, run)
            .await?
            .action_not_dispatched(id)
            .await?;
    }
    Ok(())
}

/// After a restart, replace unsettled write results from the ledger. Returns whether every
/// write is settled.
pub(crate) async fn recover_results_on(base: &Store, run: &mut Value) -> Result<bool> {
    let store = ledger_on(base, run).await?;
    let mut resolved = true;
    for target in outcome::recovery_targets(run) {
        let pending = &target.pending;
        let name = pending["name"].as_str().unwrap_or("");
        if tools::is_read(name) {
            continue;
        }
        let Some(id) = pending["action_id"].as_str() else {
            resolved = false;
            continue;
        };
        let Some(mut action) = store.action_get(id).await? else {
            resolved = false;
            continue;
        };
        if action["state"] == "uncertain" {
            action = reconcile_on(base, run, &action).await?.unwrap_or(action);
        }
        let Some(result) = outcome::recovered_result(&action) else {
            resolved = false;
            continue;
        };
        if let Some(index) = target.batch_index {
            run["batch"][index]["state"] = serde_json::json!("done");
            run["batch"][index]["result"] = result;
        } else {
            crate::agent_loop::append_tool(run, &result)?;
        }
    }
    if resolved {
        outcome::requeue_reads(run, tools::is_read);
    }
    Ok(resolved)
}

/// Tell the action's session that its outcome is uncertain, through the background notice
/// delivery that also reports finished builds; once per action revision.
async fn notify_uncertain(store: &Store, action: &Value) -> Result<()> {
    let (Some(sid), Some(id)) = (action["session_id"].as_str(), action["id"].as_str()) else {
        return Ok(());
    };
    let event = format!("action:{id}:{}", action["revision"].as_u64().unwrap_or(0));
    let key = format!("background_notice:{sid}:{event}");
    if store.get(&key).await?.is_some() {
        return Ok(());
    }
    store
        .put(
            &key,
            &serde_json::json!({"source":"action","title":action["tool"],"status":"uncertain",
                "task_id":id,"key":key,"event_key":event,"session_id":sid,"created_at":crate::now()}),
        )
        .await
}

/// One action as the Actions panels show it.
fn panel_row(action: &Value) -> Value {
    let mut row = summary(action);
    for key in [
        "session_id",
        "agent_id",
        "arguments",
        "created_at",
        "updated_at",
        "critical",
        "resolved_by",
        "requester",
        "request_link",
        "requests",
        "guard",
    ] {
        row[key] = action[key].clone();
    }
    row
}

/// The caller's newest actions, those of session `sid` or agent `agent` when given.
pub(crate) async fn panel_list(
    base: &Store,
    sid: Option<&str>,
    agent: Option<&str>,
) -> Result<Vec<Value>> {
    let store = base.for_user(base.current_user_id()).await?;
    Ok(store
        .action_recent(200)
        .await?
        .iter()
        .filter(|a| sid.is_none_or(|sid| a["session_id"] == sid))
        .filter(|a| agent.is_none_or(|agent| a["agent_id"] == agent))
        .map(panel_row)
        .collect())
}

/// Every user's newest actions, those on agent `agent` when given, newest first: the
/// administrator and Agent Operator audit views. Callers authorize first.
pub(crate) async fn audit_list(base: &Store, agent: Option<&str>) -> Result<Vec<Value>> {
    let mut rows = Vec::new();
    for user in webagent_engine::runtime::ports::ScopedStorage::all_user_ids(
        crate::store::PortStore::of(base),
    )
    .await?
    {
        rows.extend(panel_list(&base.for_user(&user).await?, None, agent).await?);
    }
    rows.sort_by_key(|row| {
        std::cmp::Reverse(
            row["updated_at"]
                .as_u64()
                .or(row["created_at"].as_u64())
                .unwrap_or(0),
        )
    });
    rows.truncate(500);
    Ok(rows)
}

/// An administrator settles another user's uncertain action `id`, recorded as theirs.
pub(crate) async fn audit_resolve(
    base: &Store,
    user: &str,
    id: &str,
    state: &str,
) -> Result<Option<Value>> {
    if !valid_id(id) {
        bail!("Invalid action ID");
    }
    let by = base.current_user_id().to_owned();
    let store = base.for_user(user).await?;
    Ok(store
        .action_resolve(id, state, &by)
        .await?
        .map(|a| panel_row(&a)))
}

/// Mark the caller's uncertain action `id` done (`completed`) or failed (`confirmed_failed`)
/// after checking its real outcome; `None` when it is not one of their uncertain actions.
pub(crate) async fn panel_resolve(
    base: &Store,
    sid: Option<&str>,
    id: &str,
    state: &str,
) -> Result<Option<Value>> {
    if !valid_id(id) {
        bail!("Invalid action ID");
    }
    let user = base.current_user_id().to_owned();
    let store = base.for_user(&user).await?;
    match store.action_get(id).await? {
        Some(action) if sid.is_none_or(|sid| action["session_id"] == sid) => {}
        _ => return Ok(None),
    }
    Ok(store
        .action_resolve(id, state, &user)
        .await?
        .map(|a| panel_row(&a)))
}

/// Mark the run's running actions uncertain.
pub(crate) async fn interrupt_run_on(base: &Store, run: &Value) -> Result<()> {
    let store = ledger_on(base, run).await?;
    for id in outcome::pending_action_ids(run) {
        store.action_interrupt(id).await?;
        if let Some(action) = store.action_get(id).await? {
            if action["state"] == "uncertain" {
                notify_uncertain(&store, &action).await?;
            }
        }
    }
    Ok(())
}

impl webagent_engine::runtime::actions::Actions<crate::store::PortStore>
    for crate::tool_execution::NativeActions
{
    fn strip(args: &Value) -> Value {
        strip(args)
    }
    fn response(action: &Value) -> Value {
        response(action)
    }
    fn summary(action: &Value) -> Value {
        summary(action)
    }
    fn ledger<'a>(
        &'a self,
        store: &'a crate::store::PortStore,
        run: &'a Value,
    ) -> impl std::future::Future<Output = Result<crate::store::PortStore>> + Send + 'a {
        async move { Ok(crate::store::PortStore(ledger_on(store, run).await?)) }
    }
    fn list_for_agent<'a>(
        &'a self,
        ledger: &'a crate::store::PortStore,
        agent: &'a str,
    ) -> impl std::future::Future<Output = Result<Vec<Value>>> + Send + 'a {
        async move { ledger.action_list(&format!("agent:{agent}")).await }
    }
    fn prepare<'a>(
        &'a self,
        store: &'a crate::store::PortStore,
        run: &'a Value,
        name: &'a str,
        args: &'a Value,
        pending_id: &'a str,
        visibility: &'a Value,
    ) -> impl std::future::Future<Output = Result<Option<Value>>> + Send + 'a {
        prepare_on(store, run, name, args, pending_id, visibility)
    }
    fn preflight<'a>(
        &'a self,
        store: &'a crate::store::PortStore,
        run: &'a mut Value,
        name: &'a str,
        args: &'a Value,
        visibility: &'a Value,
    ) -> impl std::future::Future<Output = Result<Option<Value>>> + Send + 'a {
        preflight_on(store, run, name, args, visibility)
    }
    fn claim<'a>(
        &'a self,
        store: &'a crate::store::PortStore,
        run: &'a Value,
        pending: &'a Value,
    ) -> impl std::future::Future<Output = Result<Option<Value>>> + Send + 'a {
        claim_on(store, run, pending)
    }
    fn finish<'a>(
        &'a self,
        store: &'a crate::store::PortStore,
        run: &'a Value,
        action: &'a Value,
        result: &'a Result<Value>,
    ) -> impl std::future::Future<Output = Result<Value>> + Send + 'a {
        finish_on(store, run, action, result)
    }
    fn reconcile<'a>(
        &'a self,
        store: &'a crate::store::PortStore,
        run: &'a Value,
        action: &'a Value,
    ) -> impl std::future::Future<Output = Result<Option<Value>>> + Send + 'a {
        reconcile_on(store, run, action)
    }
    fn not_dispatched<'a>(
        &'a self,
        store: &'a crate::store::PortStore,
        run: &'a Value,
        pending: &'a Value,
    ) -> impl std::future::Future<Output = Result<()>> + Send + 'a {
        not_dispatched_on(store, run, pending)
    }
    fn recover_results<'a>(
        &'a self,
        store: &'a crate::store::PortStore,
        run: &'a mut Value,
    ) -> impl std::future::Future<Output = Result<bool>> + Send + 'a {
        recover_results_on(store, run)
    }
    fn interrupt_run<'a>(
        &'a self,
        store: &'a crate::store::PortStore,
        run: &'a Value,
    ) -> impl std::future::Future<Output = Result<()>> + Send + 'a {
        interrupt_run_on(store, run)
    }
}
