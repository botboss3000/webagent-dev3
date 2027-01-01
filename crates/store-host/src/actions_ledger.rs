//! The Actions ledger on a store (moved from the root's actions host, root split P2b): run-scoped
//! ledgers, preparation, claims, outcomes, recovery of results and the Engine `Actions` port for
//! the native catalog's actions. Intent identity, outcome rules and the record repository live in
//! `webagent_actions`; model certainty cannot establish new intent.
#[allow(unused_imports)]
use crate::store::StoreExt;
use crate::Store;
use anyhow::{anyhow, bail, Result};
use serde_json::Value;
use webagent_abilities::tool_definitions::{self, DuplicateProtection, Window};
use webagent_actions::intent::{self, field, valid_id};
use webagent_actions::outcome;
#[allow(unused_imports)]
use webagent_actions::{response, strip, summary, Protection};
use webagent_actions_host_storage::ActionStore;
use webagent_native_catalog::actions_supported as supported;

pub async fn ledger_on(base: &Store, run: &Value) -> Result<Store> {
    let requester = run["requester_user_id"]
        .as_str()
        .unwrap_or(base.current_user_id());
    if requester == base.current_user_id() {
        Ok(base.clone())
    } else {
        base.for_user(requester).await
    }
}

/// A tool's repeat rules as its definition declares them: its duplicate protection and whether
/// it is ledgered (`record` `ledger` or above); `None` for a tool without a definition.
pub type Rule<'a> = Option<(Option<&'a DuplicateProtection>, bool)>;

/// The live definition's [`Rule`] for `name`, the only rules shipped code uses.
fn live_rule(name: &str) -> Rule<'static> {
    tool_definitions::get(name).map(|d| (d.duplicate_protection.as_ref(), d.ledgered))
}

/// Propose the call's action; `None` when the tool is unprotected or protection is off for
/// a new intent. Returns the ledger's `{kind, action}` decision.
pub async fn prepare_on(
    base: &Store,
    run: &Value,
    name: &str,
    args: &Value,
    pending_id: &str,
    visibility: &Value,
) -> Result<Option<Value>> {
    prepare_with(
        base,
        run,
        name,
        args,
        pending_id,
        visibility,
        live_rule(name),
    )
    .await
}

/// [`prepare_on`] with the tool's rules given (tests give their own windows; shipped code
/// passes the live definition's). `supported(name)` already covers a live definition with
/// protection or a ledger `record`, so for live rules the extra test below changes nothing.
pub async fn prepare_with(
    base: &Store,
    run: &Value,
    name: &str,
    args: &Value,
    pending_id: &str,
    visibility: &Value,
    rule: Rule<'_>,
) -> Result<Option<Value>> {
    if !(supported(name)
        || rule.is_some_and(|(protection, critical)| protection.is_some() || critical))
    {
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
    let settings = webagent_native_catalog::tool_execution::resolve(visibility, name)?;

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
        created_at: webagent_host_core::now(),
    });
    let mut candidate = candidate;
    if let Some((protection, critical)) = rule {
        let resource = field(&candidate, "resource")?.to_owned();
        let protection =
            protection.filter(|_| settings.duplicate_protection != Some(Protection::Off));
        if protection.is_none() && !critical {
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
                let now = webagent_host_core::now();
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
        // The Actions panel's Critical badge: only the guarded rung, not every ledgered call.
        candidate["critical"] =
            (critical && tool_definitions::get(name).is_none_or(|d| d.critical)).into();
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
    if webagent_engine::runtime::outside::started(run) {
        candidate["request_link"] = "outside".into();
        candidate["outside"] = serde_json::json!({
            "connection_id":run["outside"]["connection_id"],
            "client_name":webagent_engine::runtime::outside::client_name(run),
            "way":run["outside"]["way"]});
    }
    if guard.is_object() {
        candidate["guard"] = serde_json::json!({"verdict":guard["verdict"],
            "confidence":guard["confidence"],"message":guard["message"],"model":guard["model"],
            "mode":guard["mode"],"passed":guard["passed"],"error":guard["error"],
            "automation":guard["automation"]});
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
pub async fn preflight_on(
    base: &Store,
    run: &mut Value,
    name: &str,
    args: &Value,
    visibility: &Value,
) -> Result<Option<Value>> {
    preflight_with(base, run, name, args, visibility, live_rule(name)).await
}

/// [`preflight_on`] with the tool's rules given ([`prepare_with`]).
pub async fn preflight_with(
    base: &Store,
    run: &mut Value,
    name: &str,
    args: &Value,
    visibility: &Value,
    rule: Rule<'_>,
) -> Result<Option<Value>> {
    let pid = outcome::pending_id(run);
    let Some(mut prepared) = prepare_with(base, run, name, args, &pid, visibility, rule).await?
    else {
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
pub async fn claim_on(base: &Store, run: &Value, pending: &Value) -> Result<Option<Value>> {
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
pub async fn finish_on(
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
        notify_uncertain(&store, &saved, run).await?;
    }
    Ok(outcome::finished(changed, &saved, settled))
}

/// Settle an unsettled action from a native receipt without executing again; `None` when
/// no receipt proves success.
pub async fn reconcile_on(base: &Store, run: &Value, action: &Value) -> Result<Option<Value>> {
    let name = action["tool"].as_str().unwrap_or("");
    #[cfg(any(test, feature = "test-support"))]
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
pub async fn not_dispatched_on(base: &Store, run: &Value, pending: &Value) -> Result<()> {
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
pub async fn recover_results_on(base: &Store, run: &mut Value) -> Result<bool> {
    let store = ledger_on(base, run).await?;
    let mut resolved = true;
    for target in outcome::recovery_targets(run) {
        let pending = &target.pending;
        let name = pending["name"].as_str().unwrap_or("");
        if webagent_native_catalog::is_read(name) {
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
            webagent_engine::runtime::run::append_tool(
                run,
                &result,
                webagent_abilities::selection::apply_selection,
            )?;
        }
    }
    if resolved {
        outcome::requeue_reads(run, webagent_native_catalog::is_read);
    }
    Ok(resolved)
}

/// Tell the action's session that its outcome is uncertain, through the background notice
/// delivery that also reports finished builds; once per action revision. It is also reported
/// as a detected issue keyed by its tool, for `run`'s owner (docs/issue-reporting.md).
pub async fn notify_uncertain(store: &Store, action: &Value, run: &Value) -> Result<()> {
    let (Some(sid), Some(id)) = (action["session_id"].as_str(), action["id"].as_str()) else {
        return Ok(());
    };
    let event = format!("action:{id}:{}", action["revision"].as_u64().unwrap_or(0));
    let key = format!("background_notice:{sid}:{event}");
    if store.get(&key).await?.is_some() {
        return Ok(());
    }
    // Whether it counts (an administrator's, or an account with Issue Reporting on) is
    // decided at filing; an unmatched run is not reported.
    // A remote tool's own error reply (`remote_error`) is its answer, not a fault of the app.
    let remote_error = action["result"]["remote_error"] == true;
    if let Some(owner) = webagent_issue_reporting::system::run_owner(run).filter(|_| !remote_error)
    {
        webagent_issue_reporting::system::report_uncertain_action(
            action["tool"].as_str().unwrap_or("unknown tool"),
            id,
            owner,
        );
    }
    store
        .put(
            &key,
            &serde_json::json!({"source":"action","title":action["tool"],"status":"uncertain",
                "task_id":id,"run_id":action["run_id"],"key":key,"event_key":event,"session_id":sid,"created_at":webagent_host_core::now()}),
        )
        .await
}

/// One action as the Actions panels show it.
pub fn panel_row(action: &Value) -> Value {
    let mut row = summary(action);
    for key in [
        "session_id",
        "run_id",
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
    if let Some(name) = action["outside"]["client_name"].as_str() {
        row["outside"] = serde_json::json!({"client_name":name});
    }
    row
}

/// The caller's newest actions, those of session `sid` or agent `agent` when given.
pub async fn panel_list(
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
pub async fn audit_list(base: &Store, agent: Option<&str>) -> Result<Vec<Value>> {
    let mut rows = Vec::new();
    for user in webagent_engine::runtime::ports::ScopedStorage::all_user_ids(base).await? {
        let opened = base.for_user(&user).await;
        let opened = webagent_accounts_host::groups::unless_client(base, &user, opened);
        if let Some(theirs) = opened.await? {
            rows.extend(panel_list(&theirs, None, agent).await?);
        }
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
pub async fn audit_resolve(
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
pub async fn panel_resolve(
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
pub async fn interrupt_run_on(base: &Store, run: &Value) -> Result<()> {
    let store = ledger_on(base, run).await?;
    for id in outcome::pending_action_ids(run) {
        store.action_interrupt(id).await?;
        if let Some(action) = store.action_get(id).await? {
            if action["state"] == "uncertain" {
                notify_uncertain(&store, &action, run).await?;
            }
        }
    }
    Ok(())
}

impl webagent_engine::runtime::actions::Actions<Store>
    for webagent_native_catalog::tool_execution::NativeActions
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
        store: &'a Store,
        run: &'a Value,
    ) -> impl std::future::Future<Output = Result<Store>> + Send + 'a {
        async move { Ok(ledger_on(store, run).await?) }
    }
    fn list_for_agent<'a>(
        &'a self,
        ledger: &'a Store,
        agent: &'a str,
    ) -> impl std::future::Future<Output = Result<Vec<Value>>> + Send + 'a {
        async move { ledger.action_list(&format!("agent:{agent}")).await }
    }
    fn prepare<'a>(
        &'a self,
        store: &'a Store,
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
        store: &'a Store,
        run: &'a mut Value,
        name: &'a str,
        args: &'a Value,
        visibility: &'a Value,
    ) -> impl std::future::Future<Output = Result<Option<Value>>> + Send + 'a {
        preflight_on(store, run, name, args, visibility)
    }
    fn claim<'a>(
        &'a self,
        store: &'a Store,
        run: &'a Value,
        pending: &'a Value,
    ) -> impl std::future::Future<Output = Result<Option<Value>>> + Send + 'a {
        claim_on(store, run, pending)
    }
    fn finish<'a>(
        &'a self,
        store: &'a Store,
        run: &'a Value,
        action: &'a Value,
        result: &'a Result<Value>,
    ) -> impl std::future::Future<Output = Result<Value>> + Send + 'a {
        finish_on(store, run, action, result)
    }
    fn reconcile<'a>(
        &'a self,
        store: &'a Store,
        run: &'a Value,
        action: &'a Value,
    ) -> impl std::future::Future<Output = Result<Option<Value>>> + Send + 'a {
        reconcile_on(store, run, action)
    }
    fn not_dispatched<'a>(
        &'a self,
        store: &'a Store,
        run: &'a Value,
        pending: &'a Value,
    ) -> impl std::future::Future<Output = Result<()>> + Send + 'a {
        not_dispatched_on(store, run, pending)
    }
    fn recover_results<'a>(
        &'a self,
        store: &'a Store,
        run: &'a mut Value,
    ) -> impl std::future::Future<Output = Result<bool>> + Send + 'a {
        recover_results_on(store, run)
    }
    fn interrupt_run<'a>(
        &'a self,
        store: &'a Store,
        run: &'a Value,
    ) -> impl std::future::Future<Output = Result<()>> + Send + 'a {
        interrupt_run_on(store, run)
    }
}
