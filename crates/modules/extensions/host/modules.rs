//! Optional administrator-installed packages. The host owns storage and admission;
//! package reducers never receive encryption keys, raw databases or approvals.
use crate::{
    access, anyhow, bad, conflict, digest, json, key, now, required, session_agent_id, shared_chat,
    status, terminal, uuid, wake, AccountsStore, Api, ApiError, App, CancellationToken, Digest,
    Duration, File, HashMap, Json, OpenOptions, Path, PathBuf, Result, Sha256, StatusCode, Store,
    Uuid, Value, Write,
};
use axum::Extension;
use std::{
    path::{Component, Path as FsPath},
    process::Stdio,
};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use webagent_access_host_storage::AccessPolicyStore;
use webagent_access_host_storage::AccessRepositoryStore;
#[cfg(test)]
use webagent_access_host_storage::CapabilityStore;
use webagent_accounts_host::ListedAccount;
use webagent_chat_host_storage::{SessionSearch, SharedChatStore};
use webagent_platform::fs::{MetadataExt, PermissionsExt};
// The package registry (paths, manifests, availability, schemas) lives in its own crate.
use crate::store::participation::ParticipationStoreExt;
use crate::store::session::MainNotesStoreExt;
use crate::store::StoreRootExt;
#[cfg(test)]
use crate::ManagerStoreExt;
use crate::ModuleRecordsStoreExt;
use webagent_extensions_registry::{
    automation_ability_host, automation_ability_root, automation_installed, automation_probe_ready,
    forget_available, generation, health_path, installed_generation, legacy_automation_exists,
    manifest, manifest_generation, manifest_implementation, save_automation_activation,
    tool_package, IDS,
};
#[cfg(test)]
use webagent_extensions_registry::{automation_activation, automation_activation_path};
pub(crate) use webagent_extensions_registry::{
    available, enabled, is_read, owns_tool, package_ids, package_root, schemas,
};
// A bounded sealed namespace plus a bounded read page may appear in one response.
const LIMIT: usize = 8 * 1024 * 1024;
fn package_lock(app: &App, id: &str, exclusive: bool) -> Result<File> {
    package_lock_store(&app.store, id, exclusive)
}
fn package_lock_store(store: &Store, id: &str, exclusive: bool) -> Result<File> {
    if !IDS.contains(&id) {
        return Err(anyhow!("Unknown module"));
    }
    let dir = store.root.join("modules");
    std::fs::create_dir_all(&dir)?;
    use webagent_platform::fs::OpenOptionsExt;
    let file = OpenOptions::new()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .mode(0o600)
        .open(dir.join(format!("package-{id}.lock")))?;
    if exclusive {
        file.try_lock()
    } else {
        file.try_lock_shared()
    }
    .map_err(|_| anyhow!("Module lifecycle busy"))?;
    Ok(file)
}
fn host_lock(app: &App, id: &str) -> Result<File> {
    let dir = app.store.root.join("modules");
    std::fs::create_dir_all(&dir)?;
    let path = dir.join(format!(
        "{}-{}.lock",
        id,
        digest(&json!(app.store.current_user_id()))
    ));
    use webagent_platform::fs::OpenOptionsExt;
    let file = OpenOptions::new()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .mode(0o600)
        .open(path)?;
    file.try_lock().map_err(|_| anyhow!("Module busy"))?;
    Ok(file)
}
// Trusted Automation lifecycle, pinned reducer execution and current permissions.
/// Probe one current implementation and publish health only for that same activation and code version.
async fn probe_automation(app: &App, generation: &str) -> Result<bool> {
    let (path, descriptor) = manifest("automation")?;
    let implementation = manifest_implementation("automation", &path, &descriptor)?;
    if manifest_generation("automation", &path, &descriptor)? != generation {
        return Err(anyhow!("Automation activation changed before probe"));
    }
    let frame = request(
        app,
        "automation",
        "probe",
        json!({}),
        json!({}),
        generation,
        true,
        false,
        &json!({}),
    );
    let healthy = tokio::time::timeout(Duration::from_secs(2), reduce("automation", &frame))
        .await
        .is_ok_and(|result| result.is_ok_and(|reply| automation_probe_ready(&reply)));
    let (current_path, current) = manifest("automation")?;
    if manifest_generation("automation", &current_path, &current)? != generation
        || manifest_implementation("automation", &current_path, &current)? != implementation
    {
        return Err(anyhow!("Automation changed during health probe"));
    }
    write_health(
        app,
        "automation",
        generation,
        Some(&implementation),
        healthy,
    )?;
    Ok(healthy)
}
/// Enable only an explicit administrator-installed package; failed transitions stay unavailable.
/// Reads/Writes: global module_install:automation and the host activation marker. Reducers never write either.
async fn automation_lifecycle(app: &App, action: &str) -> Result<Value> {
    let known = app
        .store
        .get("module_install:automation")
        .await?
        .unwrap_or(Value::Null);
    let installed = automation_installed(&known, legacy_automation_exists(&app.store.root));
    let epoch = digest(&json!(uuid()));
    match action {
        "disable" | "uninstall" => {
            let retain = installed && action != "uninstall";
            save_automation_activation(&app.store.root, retain, false, &epoch)?;
            app.store.put("module_install:automation",&json!({"installed":retain,"enabled":false,"generation":epoch,"installed_generation":if retain{Some(epoch.as_str())}else{None},"source":"ability"})).await?;
            write_health(app, "automation", &epoch, None, false)?;
            wake::notify(app).await;
            return Ok(json!({"available":false,"retained_data":true,"installed":retain}));
        }
        "install" if installed => return Err(anyhow!("Package already exists")),
        "enable" if !installed => {
            return Err(anyhow!(
                "Known installation required; install the reviewed ability"
            ))
        }
        "install" | "enable" => {}
        _ => return Err(anyhow!("Unknown module lifecycle action")),
    }
    // Resolve a reviewed artifact before changing controls, with no legacy binary fallback.
    crate::ability_plugins::automation_service(&automation_ability_root())?;
    save_automation_activation(&app.store.root, true, false, &epoch)?;
    write_health(app, "automation", &epoch, None, false)?;
    app.store.put("module_install:automation",&json!({"installed":true,"enabled":true,"generation":epoch,"installed_generation":epoch,"source":"ability"})).await?;
    save_automation_activation(&app.store.root, true, true, &epoch)?;
    let healthy = probe_automation(app, &epoch).await;
    if !matches!(healthy, Ok(true)) {
        save_automation_activation(&app.store.root, true, false, &epoch)?;
        app.store.put("module_install:automation",&json!({"installed":true,"enabled":false,"generation":epoch,"installed_generation":epoch,"source":"ability"})).await?;
        return Err(anyhow!("Module health probe failed"));
    }
    wake::notify(app).await;
    Ok(json!({"available":available("automation"),"retained_data":true,"installed":true}))
}

/// Legacy package probes keep their existing activation-bound health format.
fn mark_health(app: &App, id: &str, gen: &str, healthy: bool) -> Result<()> {
    write_health(app, id, gen, None, healthy)
}
/// Publish content-free probe evidence for one activation and optional native implementation binding.
fn write_health(
    app: &App,
    id: &str,
    gen: &str,
    implementation: Option<&str>,
    healthy: bool,
) -> Result<()> {
    let dir = app.store.root.join("modules");
    std::fs::create_dir_all(&dir)?;
    let file = health_path(&app.store.root, id);
    let temp = dir.join(format!(".health-{}.tmp", uuid()));
    use webagent_platform::fs::OpenOptionsExt;
    let mut output = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&temp)?;
    output.write_all(&serde_json::to_vec(
        &json!({"generation":gen,"implementation":implementation,"healthy":healthy,"checked_at":now()}),
    )?)?;
    output.sync_all()?;
    std::fs::rename(temp, file)?;
    forget_available();
    Ok(())
}
pub(crate) async fn binding_lease_store(store: &Store, run: &Value) -> Result<Option<File>> {
    if run["module_binding"].is_null() {
        return Ok(None);
    }
    let id = run["module_binding"]["id"]
        .as_str()
        .ok_or_else(|| anyhow!("Invalid module binding"))?;
    let lease = package_lock_store(store, id, false)?;
    if !binding_valid_store(store, run).await {
        return Err(anyhow!("Module admission revoked"));
    }
    Ok(Some(lease))
}
async fn administrator(app: &App) -> bool {
    app.store
        .account_by_id(shared_chat::actor(app))
        .await
        .ok()
        .flatten()
        .and_then(|v| access::Principal::from_account(&v).ok())
        .is_some_and(|p| p.active() && p.administrator())
}
/// Install the app-owned pure-process sandbox before replaceable Automation code executes.
/// The outbound transport keeps its existing network-capable path; packages cannot select this boundary.
fn reducer_process(id: &str, executable: &FsPath) -> Result<tokio::process::Command> {
    // Outside tests the confined reducer starts through this app's own executable in
    // `--sandbox-exec` mode (`crate::sandbox_exec`), which applies the same pre-exec sandbox
    // and then runs it. Starting that launcher needs no pre-exec hook, so the loop spawns it
    // without fork copying the loop's whole memory map, as it did about every 2 seconds.
    // Unit tests run in the test harness, which has no such mode, so they keep the hook.
    #[cfg(not(test))]
    if automation_ability_host(id) {
        let mut command = tokio::process::Command::new(std::env::current_exe()?);
        command
            .arg(crate::SANDBOX_EXEC)
            .arg(executable)
            .env_clear()
            .env("PATH", "/usr/bin:/bin");
        return Ok(command);
    }
    let mut command = tokio::process::Command::new(executable);
    if automation_ability_host(id) {
        let sandbox = crate::engine_sandbox::prepare(executable)?;
        // SAFETY: preparation allocates and holds the path rules in the parent; the pre-exec
        // closure only applies that Landlock/seccomp/descriptor fence between fork and exec.
        #[cfg(unix)]
        unsafe {
            command.pre_exec(move || sandbox.apply());
        }
        #[cfg(not(unix))]
        let _ = sandbox;
        command.current_dir("/");
    }
    command.env_clear().env("PATH", "/usr/bin:/bin");
    Ok(command)
}
async fn reduce(id: &str, request: &Value) -> Result<Value> {
    let (executable, descriptor) = manifest(id)?;
    let pinned = manifest_generation(id, &executable, &descriptor)?;
    let implementation = manifest_implementation(id, &executable, &descriptor)?;
    if automation_ability_host(id) && request["context"]["generation"] != pinned {
        return Err(anyhow!("Module changed before request"));
    }
    let mut child = reducer_process(id, &executable)?
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .spawn()?;
    let mut bytes = serde_json::to_vec(request)?;
    if bytes.len() > LIMIT {
        return Err(anyhow!("Module request limit"));
    }
    bytes.push(b'\n');
    let input = child
        .stdin
        .take()
        .ok_or_else(|| anyhow!("Module input unavailable"))?;
    let output = child
        .stdout
        .take()
        .ok_or_else(|| anyhow!("Module output unavailable"))?;
    let mut result = tokio::time::timeout(Duration::from_secs(20), async move {
        let mut input = input;
        input.write_all(&bytes).await?;
        input.shutdown().await?;
        let mut line = Vec::new();
        let reader = BufReader::new(output);
        use tokio::io::AsyncReadExt;
        let mut bounded = reader.take((LIMIT + 1) as u64);
        bounded.read_until(b'\n', &mut line).await?;
        if line.len() > LIMIT {
            return Err(anyhow!("Module response limit"));
        }
        let value: Value = serde_json::from_slice(&line)?;
        Ok::<_, anyhow::Error>(value)
    })
    .await
    .map_err(|_| anyhow!("Module timeout"))??;
    let _ = child.kill().await;
    let _ = child.wait().await;
    let (current_path, current) = manifest(id)?;
    // Compatible replacement retains the admitted immutable executable. Removal
    // or an activation change still withholds its result before namespace CAS.
    if manifest_generation(id, &current_path, &current)? != pinned {
        return Err(anyhow!("Module changed during request"));
    }
    if result["ok"] != true {
        return Err(anyhow::Error::new(Refusal(safe_rejection(
            result["error"].as_str().unwrap_or("module_rejected"),
        ))));
    }
    if !result["state"].is_object() {
        return Err(anyhow!("Invalid module state"));
    }
    result["_host_implementation"] = json!(implementation);
    Ok(result)
}
/// The package answered no: the host stores nothing of a refused request.
#[derive(Debug)]
struct Refusal(&'static str);
impl std::fmt::Display for Refusal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.0)
    }
}
impl std::error::Error for Refusal {}
/// An automation call the package refused, as its reason and a certain no-change, so the agent
/// can correct it; any other error stays one, whose outcome is unknown.
fn refusal_result(id: &str, result: Result<Value>) -> Result<Value> {
    match result {
        Err(error) if id == "automation" => match error.downcast_ref::<Refusal>() {
            Some(refusal) => Ok(
                json!({"status":"rejected","error_kind":"invalid_arguments","no_effect":true,
                "output":refusal.0}),
            ),
            None => Err(error),
        },
        result => result,
    }
}
fn safe_rejection(error: &str) -> &'static str {
    match error {
        "revision_conflict" | "revision conflict" => "revision_conflict",
        "human_activation_required" => "human_activation_required",
        "automation_capacity" | "event_queue_capacity" => "automation_capacity",
        "unsupported_runner" => "unsupported_runner",
        "critical_tools_need_approval" => {
            "critical_tools_need_approval: only a call the user approved on its card may name critical_tools"
        }
        "critical_tools_required" => {
            "critical_tools_required: the user approved critical tools for this automation as it is; pass critical_tools again to have them approve the change, or [] to give the approval up"
        }
        "unsupported_or_missing_destination" => "destination_required",
        "recurring_schedules_disabled" => "recurring_schedules_disabled",
        "event_subscriptions_disabled" => "event_subscriptions_disabled",
        "automation_busy" => "automation_busy",
        "inactive_occurrence" => "inactive_occurrence",
        "origin_occurrence_required" => "origin_occurrence_required",
        "not_found" | "occurrence_not_found" => "not_found",
        "unsupported_operation" | "unsupported operation" => "unsupported_operation",
        _ => "invalid_arguments_or_unavailable",
    }
}
fn request(
    app: &App,
    id: &str,
    op: &str,
    args: Value,
    state: Value,
    gen: &str,
    admin: bool,
    dispatch: bool,
    scope: &Value,
) -> Value {
    json!({"protocol":1,"operation":op,"args":args,"state":state,"now_ms":now()*1000,
        "context":{"user_id":app.store.current_user_id(),"agent_id":scope["agent_id"],"session_id":scope["session_id"],"settings":scope["settings"],"startup":scope["startup"],"origin_occurrence":scope["origin_occurrence"],"interactive_user":scope["interactive_user"],"time_zone":scope["time_zone"],"generation":gen,"administrator":admin,"dispatch_authorized":dispatch,"module_id":id,"latest_event_seq":scope["latest_event_seq"],"event_scan_cursor":scope["event_scan_cursor"],"readable_agents":scope["readable_agents"],"origin_outside":scope["origin_outside"],"endorsed":scope["endorsed"],"tools_approved":scope["tools_approved"]}})
}
// Caller input never supplies this read authority. Filter before package pagination.
fn scoped_read_operation(op: &str) -> bool {
    matches!(
        op,
        "list_automations"
            | "list_event_subscriptions"
            | "history"
            | "get_automation"
            | "get_automation_history"
    )
}
async fn readable_agents(app: &App, envelope: &Value, scope: &Value) -> Vec<String> {
    let candidates: std::collections::BTreeSet<String> = if scope["interactive_user"] == true {
        envelope["state"]["definitions"]
            .as_object()
            .into_iter()
            .flatten()
            .filter_map(|(_, definition)| definition["agent_id"].as_str().map(str::to_owned))
            .collect()
    } else {
        scope["agent_id"]
            .as_str()
            .into_iter()
            .map(str::to_owned)
            .collect()
    };
    let mut allowed = Vec::new();
    for agent in candidates {
        if execution_scope(app, &agent, None, false).await.is_ok() {
            allowed.push(agent);
        }
    }
    allowed
}
fn apply_completion_ack(envelope: &mut Value, completed_oid: Option<&str>) {
    if let Some(oid) = completed_oid {
        if let Some(tracking) = envelope["admission_results"].as_object_mut() {
            tracking.remove(oid);
        }
    }
}
/// Private schedule namespaces are available only after host-side Notes binding
/// checks. HTTP callers cannot manufacture this trusted execution-scope marker.
fn main_notes_schedule_guard(op: &str, args: &Value, scope: &Value) -> Result<()> {
    if matches!(op, "schedule_task" | "remind_me" | "event_subscribe") {
        let id = args["request_id"].as_str().unwrap_or("");
        if id.starts_with("main-notes-review-")
            || id.starts_with("main-notes-action-") && scope["main_notes_binding_verified"] != true
        {
            return Err(anyhow!("Main Notes schedules require coordinator binding"));
        }
    }
    if op == "update_automation" {
        let id = args["id"].as_str().unwrap_or("");
        if id.starts_with("main-notes-review-")
            || id.starts_with("main-notes-action-") && scope["main_notes_binding_verified"] != true
        {
            return Err(anyhow!("Main Notes schedules require coordinator binding"));
        }
    }
    Ok(())
}
async fn perform(
    app: &App,
    id: &str,
    op: &str,
    args: Value,
    expected: Option<u64>,
    receipt: Option<(&str, &str)>,
    internal: bool,
    scope: Value,
) -> Result<Value> {
    if id == "automation" && !internal {
        main_notes_schedule_guard(op, &args, &scope)?;
    }
    let _package_lease = if internal {
        None
    } else {
        Some(package_lock(app, id, false)?)
    };
    let _lock = if internal {
        None
    } else {
        Some(host_lock(app, id)?)
    };
    if id == "outbound_notifications" && !administrator(app).await {
        return Err(anyhow!("Administrator required"));
    }
    let gen = generation(id)?;
    let installed = app.store.get(&format!("module_install:{id}")).await?;
    if !installed.is_some_and(|record| record["enabled"] == true && record["generation"] == gen) {
        return Err(anyhow!("Module installation unavailable"));
    }
    if !internal && !available(id) {
        return Err(anyhow!(
            "Module service unavailable: its health check is failing or stale; try again shortly"
        ));
    }
    let mut envelope = app.store.module_state(id).await?;
    // Internal host calls compare against this copy to skip rewriting an unchanged envelope.
    let loaded = internal.then(|| envelope.clone());
    let (_, descriptor) = manifest(id)?;
    if !internal
        && !descriptor["public_operations"]
            .as_array()
            .is_some_and(|ops| ops.iter().any(|v| v == op))
    {
        return Err(anyhow!("Module public operation unavailable"));
    }
    let readonly = descriptor["read_operations"]
        .as_array()
        .is_some_and(|ops| ops.iter().any(|v| v == op));
    let receipt = if readonly { None } else { receipt };
    let revision = envelope["revision"].as_u64().unwrap_or(0);
    if expected.is_some_and(|v| v != revision) {
        return Err(anyhow!("Module revision changed"));
    }
    if let Some((rid, input_digest)) = receipt {
        if let Some(saved) = envelope["receipts"][rid].as_object() {
            if saved.get("digest") == Some(&json!(input_digest)) {
                return Ok(saved.get("result").cloned().unwrap_or(Value::Null));
            }
            return Err(anyhow!("Module request identifier reused"));
        }
    }
    let admin = administrator(app).await;
    let mut scope = scope;
    if id == "automation" && !internal && readonly && scoped_read_operation(op) {
        scope["readable_agents"] = json!(readable_agents(app, &envelope, &scope).await);
    }
    if IDS.contains(&id) {
        scope["latest_event_seq"] = json!(app.store.notification_page(i64::MAX, 1).await?
            ["latest_seq"]
            .as_i64()
            .unwrap_or(0));
    }
    if envelope["generation"].is_string() && envelope["generation"] != gen {
        let reset = reduce(
            id,
            &request(
                app,
                id,
                "deactivate",
                json!({}),
                envelope["state"].clone(),
                &gen,
                admin,
                false,
                &scope,
            ),
        )
        .await?;
        envelope["state"] = reset["state"].clone();
        envelope["pending"] = json!([]);
        envelope["admission_results"] = json!({});
    }
    let completed_oid = if internal && op == "complete" {
        args["occurrence_id"].as_str().map(str::to_owned)
    } else {
        None
    };
    let result = reduce(
        id,
        &request(
            app,
            id,
            op,
            args,
            envelope["state"].clone(),
            &gen,
            admin,
            internal,
            &scope,
        ),
    )
    .await?;
    envelope["state"] = result["state"].clone();
    // Completion delivery and retry classification share this namespace CAS.
    // A crash cannot deliver one terminal failure twice and exhaust its retry budget.
    apply_completion_ack(&mut envelope, completed_oid.as_deref());

    envelope["generation"] = json!(gen);
    if !envelope["pending"].is_array() {
        envelope["pending"] = json!([]);
    }
    if let Some(admissions) = result["admissions"].as_array() {
        let pending = envelope["pending"]
            .as_array_mut()
            .ok_or_else(|| anyhow!("Module admission queue missing"))?;
        if admissions.len() > 128 || pending.len() + admissions.len() > 256 {
            return Err(anyhow!("Module admission queue full"));
        }
        for admission in admissions {
            let oid = admission["occurrence_id"]
                .as_str()
                .ok_or_else(|| anyhow!("Occurrence identity missing"))?;
            if oid.is_empty() || oid.len() > 256 {
                return Err(anyhow!("Invalid occurrence identity"));
            }
            if !pending.iter().any(|v| v["occurrence_id"] == oid) {
                pending.push(admission.clone());
            }
        }
    }
    // An internal call without a receipt that left the envelope as loaded (apart from the
    // reducer's revision bump) has nothing to persist; idle ticks otherwise rewrite it each second.
    let unchanged = if let Some(loaded) = loaded.as_ref().filter(|_| receipt.is_none()) {
        envelope["generation"] == gen && webagent_extensions::health::unchanged(loaded, &envelope)
    } else {
        readonly
            && envelope["generation"] == gen
            && envelope["state"] == app.store.module_state(id).await?["state"]
    };
    let mut public = json!({"result":result["result"],"revision":if unchanged{revision}else{revision+1},"available":true});
    if automation_ability_host(id) {
        public["implementation_generation"] = result["_host_implementation"].clone();
    }
    if unchanged {
        return Ok(public);
    }
    if let Some((rid, input_digest)) = receipt {
        if !envelope["receipts"].is_object() {
            envelope["receipts"] = json!({});
        }
        envelope["receipts"][rid] = json!({"digest":input_digest,"result":public});
    }
    trim_record(id, &mut envelope);
    app.store.module_cas(id, revision, &envelope).await?;
    if !internal {
        wake::notify(app).await;
    }
    Ok(public)
}
/// Bounds a package's record right before a write (`webagent_extensions::record`).
fn trim_record(id: &str, envelope: &mut Value) {
    let now_ms = i64::try_from(now_ms()).unwrap_or(i64::MAX);
    webagent_extensions::record::trim(id, envelope, now_ms);
}
/// Active automations that deliver into or were created by `sid`; Main Notes bootstraps stay with their owner.
pub(crate) async fn session_automations(app: &App, sid: &str) -> Result<Vec<Value>> {
    let envelope = app.store.module_state("automation").await?;
    let definitions = envelope["state"]["definitions"].as_object();
    Ok(definitions
        .into_iter()
        .flat_map(|items| items.values())
        .filter(|d| {
            d["status"] == "active"
                && (d["destination"]["session_id"] == sid || d["origin_session_id"] == sid)
                && d["trigger"]["kind"] != "main_notes"
                && !d["id"].as_str().unwrap_or("").starts_with("main-notes-")
        })
        .cloned()
        .collect())
}
/// Cancel every automation that delivers into, or was created by, deleted conversation `sid`.
pub(crate) async fn cancel_session_automations(app: &App, sid: &str) -> Result<()> {
    let envelope = app.store.module_state("automation").await?;
    let definitions = envelope["state"]["definitions"].as_object();
    for d in definitions.into_iter().flat_map(|items| items.values()) {
        if (d["destination"]["session_id"] != sid && d["origin_session_id"] != sid)
            || !matches!(d["status"].as_str(), Some("active" | "paused"))
        {
            continue;
        }
        let args = json!({"id":d["id"],"expected_revision":d["revision"]});
        let scope = json!({"agent_id":d["agent_id"],"session_id":sid});
        perform(
            app,
            "automation",
            "cancel_automation",
            args,
            None,
            None,
            false,
            scope,
        )
        .await?;
    }
    Ok(())
}
/// Pause this conversation's active automations; the agent resumes them after user confirmation.
pub(crate) async fn pause_session_automations(app: &App, sid: &str) -> Result<Vec<Value>> {
    let mut paused = Vec::new();
    for d in session_automations(app, sid).await? {
        let args = json!({"id":d["id"],"expected_revision":d["revision"]});
        let scope = json!({"agent_id":d["agent_id"],"session_id":sid});
        perform(
            app,
            "automation",
            "pause_automation",
            args,
            None,
            None,
            false,
            scope,
        )
        .await?;
        paused.push(d);
    }
    Ok(paused)
}
/// A Main Notes binding check that fails before dispatch: nothing ran, so the agent gets the
/// reason and can correct the call instead of a "may have taken effect" result.
fn binding_refusal(reason: &str) -> Value {
    json!({"status":"error","error_kind":"invalid_main_notes_binding","no_effect":true,"output":reason})
}
/// This session's Main Notes state when Main Chat may own its schedules: the Main Notes
/// ability is on, Main Chat is enabled and this is its session.
async fn main_notes_schedule_notes(store: &Store, agent: &str, sid: &str) -> Result<Option<Value>> {
    if !crate::main_chat::ability_on(store, agent).await? {
        return Ok(None);
    }
    let notes = store.for_agent(agent).await?.main_chat_state().await?;
    Ok((notes["settings"]["enabled"] == true && notes["session_id"] == sid).then_some(notes))
}
pub(crate) async fn tool_call(
    app: &App,
    sid: &str,
    rid: &str,
    name: &str,
    args: &Value,
    pending_id: &str,
    cancel: CancellationToken,
) -> Result<Value> {
    if cancel.is_cancelled() {
        return Err(anyhow!("Cancelled"));
    }
    let id = tool_package(name).ok_or_else(|| anyhow!("Module tool unavailable"))?;
    let run_app = shared_chat::scope(app.clone(), sid)
        .await
        .map_err(|_| anyhow!("Session unavailable"))?;
    let mut scoped = run_app;
    scoped.store = scoped.store.for_user(shared_chat::actor(app)).await?;
    scoped.chat_actor = None;
    scoped.chat_access = None;
    let mut args = args.clone();
    if args.is_object() {
        args["origin_session_id"] = json!(sid);
    }
    let agent = session_agent_id(app, sid)
        .await
        .map_err(|_| anyhow!("Agent unavailable"))?;
    if let Some(target) = args["id"].as_str() {
        if target.starts_with("main-notes-action-") || target.starts_with("main-notes-review-") {
            if main_notes_schedule_notes(&scoped.store, &agent, sid)
                .await?
                .is_none()
            {
                return Err(anyhow!("Only Main Chat manages Main Notes schedules"));
            }
        }
        let state = scoped.store.module_state(id).await?;
        if let Some(owner) = state["state"]["definitions"][target]["agent_id"].as_str() {
            if owner != agent {
                return Err(anyhow!("Automation belongs to another agent"));
            }
        }
    }
    if let Some(binding) = args.get("main_notes_action").filter(|v| !v.is_null()) {
        if !matches!(name, "schedule_task" | "remind_me" | "update_automation") {
            return Err(anyhow!(
                "Main Notes action binding requires a schedule operation"
            ));
        }
        let Some(notes) = main_notes_schedule_notes(&scoped.store, &agent, sid).await? else {
            return Ok(binding_refusal(
                "Only Main Chat coordinates Main Notes schedules",
            ));
        };
        let topic = binding["topic_id"]
            .as_str()
            .ok_or_else(|| anyhow!("Topic ID required"))?
            .to_owned();
        let entry = binding["entry_id"]
            .as_str()
            .ok_or_else(|| anyhow!("Entry ID required"))?
            .to_owned();
        let action = &notes["topics"][&topic]["entries"][&entry];
        let action_id = format!(
            "main-notes-action-{}",
            &digest(&json!([agent, topic, entry]))[..40]
        );
        let updating = name == "update_automation";
        if updating && args["id"] != action_id {
            return Ok(binding_refusal(
                "Schedule identity does not match the Main Notes action",
            ));
        }
        let existing = if updating {
            scoped.store.module_state("automation").await?["state"]["definitions"][&action_id]
                .clone()
        } else {
            Value::Null
        };
        let trigger = if updating && args["trigger"].is_null() {
            if action["timing"]["kind"] == "delay"
                && existing["trigger"]["kind"] == "once"
                && existing["main_notes_intent"]
                    == crate::main_chat::action_intent(&notes["topics"][&topic], action)
            {
                action["timing"].clone()
            } else {
                existing["trigger"].clone()
            }
        } else {
            args["trigger"].clone()
        };
        let prompt = if updating && args["prompt"].is_null() {
            existing["prompt"].clone()
        } else {
            args["prompt"].clone()
        };
        if action.is_null()
            || action["timing"].is_null()
            || action["timing"] != trigger
            || action["text"] != prompt
        {
            return Ok(binding_refusal(
                "Schedule prompt and timing must match the current Main Notes action",
            ));
        }
        if matches!(action["state"].as_str(), Some("done" | "cancelled")) {
            return Ok(binding_refusal("Action is already terminal"));
        }
        if name != "remind_me" {
            let destination = if updating && args["destination"].is_null() {
                &existing["destination"]
            } else {
                &args["destination"]
            };
            let kind = destination["type"]
                .as_str()
                .or_else(|| destination["kind"].as_str())
                .unwrap_or("");
            if !matches!(kind, "existing_chat" | "existing_session" | "chat")
                || destination["session_id"] != sid
            {
                return Ok(binding_refusal(
                    "Main Notes schedules must explicitly target Main Chat",
                ));
            }
        }
        let intent = crate::main_chat::action_intent(&notes["topics"][&topic], action);
        if !updating {
            args["request_id"] = json!(action_id);
        }
        args["main_notes_intent"] = json!(intent);
    } else if name == "update_automation"
        && args["id"]
            .as_str()
            .is_some_and(|v| v.starts_with("main-notes-action-"))
    {
        return Ok(binding_refusal(
            "Main Notes updates require their current action binding",
        ));
    }
    let mut scope = execution_scope(&scoped, &agent, Some(sid), false).await?;
    scope["main_notes_binding_verified"] =
        json!(args.get("main_notes_action").is_some_and(|v| !v.is_null()));
    let run = app.run(rid).await?;
    // An automation that an outside agent's run makes or changes stays tied to its connection.
    scope["origin_outside"] = webagent_outside_agents::child(&run["outside"]);
    let theirs = approval_speaks_for_actor(app, sid, &agent).await?;
    scope["endorsed"] = json!(theirs && accepted_call(&run, pending_id));
    scope["tools_approved"] = json!(theirs && approved_tools_call(&run, pending_id));
    if name == "remember_automation_state" {
        if run["module_binding"]["id"] != "automation"
            || run["requester_user_id"] != shared_chat::actor(app)
            || !run["module_binding"]["automation_id"].is_string()
            || !run["module_binding"]["occurrence_id"].is_string()
        {
            return Err(anyhow!("Automation occurrence unavailable"));
        }
        // The run that an automation started names its own automation and occurrence; the
        // model never passes them.
        args["id"] = run["module_binding"]["automation_id"].clone();
        args["occurrence_id"] = run["module_binding"]["occurrence_id"].clone();
        scope["origin_occurrence"] = run["module_binding"]["occurrence_id"].clone();
    }
    let result = perform(
        &scoped,
        id,
        name,
        args.clone(),
        None,
        Some((pending_id, &digest(&args))),
        false,
        scope,
    )
    .await;
    refusal_result(id, result)
}
/// The settings an automation definition's agent allows for a tick, or None when it is not
/// allowed. A deleted agent (by anyone) and the other lasting refusals for one agent give None,
/// so they never stop the person's other automations; any other error ends the tick before
/// anything moves, so the next tick tries again.
async fn definition_scope(app: &App, agent: &str) -> Result<Option<Value>> {
    if crate::tools::native_host::agent_owner(app, agent)
        .await?
        .is_none()
    {
        return Ok(None);
    }
    match execution_scope(app, agent, None, false).await {
        Ok(scope) => Ok(Some(scope)),
        // Not allowed skips the definition's events in this tick for good (the cursor moves
        // on), so only refusals that last count: anything else, such as a failed read or a
        // passing file error, ends the tick and the next one tries again.
        Err(error) if is_lasting_refusal(&error) => Ok(None),
        Err(error) => Err(error),
    }
}
/// What the agents of a person's automations say in one tick, by agent.
struct TickAgents {
    settings: Value,
    allowed: Value,
    /// Agents whose owner's account record cannot be read (#998): nothing of theirs runs and the
    /// reducer keeps what they miss, while the person's other automations go on.
    held: Value,
}
impl TickAgents {
    fn empty() -> Self {
        Self {
            settings: json!({}),
            allowed: json!({}),
            held: json!({}),
        }
    }
}
async fn tick_agents(app: &App, envelope: &Value) -> Result<TickAgents> {
    let mut agents = TickAgents::empty();
    let definitions = envelope["state"]["definitions"].as_object();
    for definition in definitions.into_iter().flatten().map(|(_, d)| d) {
        let agent = definition["agent_id"].as_str().unwrap_or("shared_default");
        if agents.settings.get(agent).is_some() {
            continue;
        }
        let scope = match definition_scope(app, agent).await {
            Ok(scope) => scope,
            Err(_) if owner_unreadable(app, agent).await? => {
                agents.held[agent] = json!(true);
                None
            }
            Err(error) => return Err(error),
        };
        agents.allowed[agent] = json!(scope.is_some());
        agents.settings[agent] = scope.map_or_else(|| json!({}), |scope| scope["settings"].clone());
    }
    Ok(agents)
}
async fn owner_unreadable(app: &App, agent: &str) -> Result<bool> {
    let Some(owner) = crate::tools::native_host::agent_owner(app, agent).await? else {
        return Ok(false);
    };
    Ok(app.store.listed_account(&owner).await? == ListedAccount::Unreadable)
}
/// Pages of missed events in one tick; further ones follow in the next ticks.
const HELD_PAGES: usize = 8;
/// The next events for watches that are behind since their agent was held, by the position each
/// stopped at, oldest first. Only for agents that are allowed again.
async fn held_events(app: &App, envelope: &Value, allowed: &Value) -> Result<Value> {
    let positions: std::collections::BTreeSet<i64> = envelope["state"]["definitions"]
        .as_object()
        .into_iter()
        .flatten()
        .filter(|(_, definition)| {
            definition["status"] == "active"
                && definition["agent_id"]
                    .as_str()
                    .is_some_and(|agent| allowed[agent] == true)
        })
        .filter_map(|(_, definition)| definition["held_seq"].as_i64())
        .collect();
    let mut pages = json!({});
    for from in positions.into_iter().take(HELD_PAGES) {
        pages[from.to_string()] = app.store.module_events(from).await?;
    }
    Ok(pages)
}
/// Refusals for one agent that the next tick would repeat: the Automation ability is off or
/// unavailable to the person, the agent is gone or stopped by the safety check, or its owner
/// record disagrees.
fn is_lasting_refusal(error: &anyhow::Error) -> bool {
    if webagent_storage::agent_stop::is_stopped(error) {
        return true;
    }
    let text = error.to_string();
    [
        "Automation ability",
        "Automation is switched off",
        "Agent not found",
        "Agent owner conflict",
    ]
    .iter()
    .any(|known| text.starts_with(known))
}
/// The pending calls of `run`: the single one and a parallel turn's.
fn pending_calls(run: &Value) -> impl Iterator<Item = &Value> {
    std::iter::once(&run["pending"]).chain(
        run["batch"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|item| &item["pending"]),
    )
}
/// Whether the person themself approved, on its card, that call `pending_id` of `run` names
/// critical tools for an automation. No guard answer and no earlier approval stands in for it.
fn approved_tools_call(run: &Value, pending_id: &str) -> bool {
    pending_calls(run).any(|call| {
        call["id"] == pending_id
            && call["human_approved"] == true
            && call["saved_approval"].is_null()
            && call["automation_tools"].is_array()
    })
}
/// Whether an approval in chat `sid` also covers what the actor's automation does later. Not for
/// staff in somebody else's chat: their automation runs with their own rights, and the chat's
/// owner approved only the one call.
pub(crate) async fn approval_speaks_for_actor(app: &App, sid: &str, agent: &str) -> Result<bool> {
    let actor = shared_chat::actor(app);
    Ok(actor == app.store.current_user_id()
        || !shared_chat::live_access(&app.store, actor, sid, agent)
            .await?
            .staff_in_chat)
}
/// Whether the person accepted call `pending_id` of `run`: they approved it, or the critical
/// tool guard matched it to a message of theirs. An automation saved by such a call speaks for
/// them later; one the agent saved without it does not. An approval given earlier, such as an
/// automation's for its own runs, lets the call run but accepts no new words.
fn accepted_call(run: &Value, pending_id: &str) -> bool {
    pending_calls(run).any(|call| {
        call["id"] == pending_id
            && call["saved_approval"].is_null()
            && call["guard"]["automation"].is_null()
            && (call["human_approved"] == true || call["guard"]["passed"] == true)
    })
}
/// The refusal for an agent whose Automation is switched off, naming the page that switches it
/// on and, for someone who may not change the agent, its owner instead.
async fn automation_off(app: &App, agent: &str) -> anyhow::Error {
    let can_manage = app
        .store
        .agent_authority(app.store.current_user_id(), agent)
        .await
        .is_ok_and(|rights| rights["can_manage"] == true);
    let page = format!("/agent/{agent}/abilities");
    let action = if can_manage {
        "Switch it on"
    } else {
        "Ask its owner to switch it on"
    };
    anyhow!(
        "Automation is switched off for this agent. {action} in the agent's Abilities page: {page}"
    )
}
async fn execution_scope(
    app: &App,
    agent: &str,
    sid: Option<&str>,
    interactive: bool,
) -> Result<Value> {
    let access = app
        .store
        .live_access(app.store.current_user_id(), agent)
        .await?;
    if !access.admitted() {
        return Err(anyhow!("Automation ability unavailable"));
    }
    // The level's own exposure is already part of the permission: off there is Off here.
    if access.ability_permission("automation") == access::Permission::Off {
        return Err(automation_off(app, agent).await);
    }
    let visibility = app
        .store
        .for_agent(agent)
        .await?
        .agent_abilities_for(agent)
        .await?;
    let mut settings = visibility["settings"]["automation"].clone();
    // The agent owner's plan caps the automations one account keeps alive (the service's own
    // default is 20).
    if let Some(cap) = access.owner_totals().automations {
        let own = settings["max_automations_per_user"].as_u64().unwrap_or(20);
        if !settings.is_object() {
            settings = json!({});
        }
        settings["max_automations_per_user"] = json!(own.min(u64::from(cap)));
    }
    // The caller's saved time zone: remind_me's default for a local time given without one.
    let time_zone = app
        .store
        .user_profile(app.store.current_user_id())
        .await
        .ok()
        .flatten()
        .map(|profile| profile["time_zone"].clone())
        .unwrap_or(Value::Null);
    Ok(
        json!({"agent_id":agent,"session_id":sid,"settings":settings,"interactive_user":interactive,"time_zone":time_zone}),
    )
}
pub(crate) async fn admin_list(Extension(app): Extension<App>) -> Api {
    if !administrator(&app).await {
        return Err(ApiError(
            StatusCode::FORBIDDEN,
            "Administrator required".into(),
        ));
    }
    let mut modules = Vec::new();
    for id in IDS {
        let record = app
            .store
            .get(&format!("module_install:{id}"))
            .await?
            .unwrap_or(Value::Null);
        let installed = if automation_ability_host(id) {
            automation_installed(&record, legacy_automation_exists(&app.store.root))
        } else {
            package_root(id).is_some_and(|root| root.join("package.json").is_file())
        };
        let enabled = record["enabled"] == true;
        modules.push(json!({"id":id,"label":if id=="automation"{"Automation"}else{"Outbound Notifications"},"installed":installed,"available":available(id),"enabled":enabled,"protocol":1}));
    }
    Ok(Json(json!({"modules":modules})))
}
pub(crate) async fn status_api(Extension(app): Extension<App>, Path(id): Path<String>) -> Api {
    if package_root(&id).is_none() {
        return Err(bad("Unknown module"));
    }
    if id == "outbound_notifications" && !administrator(&app).await {
        return Err(ApiError(
            StatusCode::FORBIDDEN,
            "Administrator required".into(),
        ));
    }
    let state = app.store.module_state(&id).await?;
    let installed = if automation_ability_host(&id) {
        let record = app
            .store
            .get("module_install:automation")
            .await?
            .unwrap_or(Value::Null);
        automation_installed(&record, legacy_automation_exists(&app.store.root))
    } else {
        package_root(&id).is_some_and(|root| root.join("package.json").is_file())
    };
    Ok(Json(
        json!({"available":available(&id),"id":id,"revision":state["revision"],"protocol":1,"installed":installed,"healthy":available(&id),"event_gap":state["event_gap"]}),
    ))
}
/// The texts a person puts into the automation that `op` saves.
fn automation_words(op: &str, args: &Value) -> String {
    match op {
        "schedule_task" | "remind_me" | "event_subscribe" | "update_automation" => {
            crate::manager::written::words(args)
        }
        _ => String::new(),
    }
}
pub(crate) async fn call_api(
    Extension(app): Extension<App>,
    Path(id): Path<String>,
    Json(body): Json<Value>,
) -> Api {
    if id == "outbound_notifications" && !administrator(&app).await {
        return Err(ApiError(
            StatusCode::FORBIDDEN,
            "Administrator required".into(),
        ));
    }
    let op = required(&body, "action", 64)?;
    if matches!(
        op,
        "tick"
            | "deactivate"
            | "reserve_delivery"
            | "execute_delivery"
            | "admitted"
            | "complete"
            | "outside_refused"
    ) {
        return Err(bad("Internal operation"));
    }
    let rid = required(&body, "client_request_id", 128)?;
    let requested = body["agent_id"]
        .as_str()
        .or_else(|| body["args"]["agent_id"].as_str());
    let state = app.store.module_state(&id).await?;
    let owner = body["args"]["id"]
        .as_str()
        .and_then(|target| state["state"]["definitions"][target]["agent_id"].as_str());
    if owner.is_some() && requested.is_some() && owner != requested {
        return Err(bad("Automation agent mismatch"));
    }
    let agent = owner.or(requested).unwrap_or("shared_default");
    let scope = if id == "automation" && scoped_read_operation(op) && owner.is_none() {
        json!({"interactive_user":true})
    } else if id == "automation" {
        execution_scope(&app, agent, body["session_id"].as_str(), true)
            .await
            .map_err(|error| {
                let message = error.to_string();
                let message = if message == "Automation ability unavailable"
                    || message.starts_with("Automation is switched off")
                {
                    message
                } else {
                    "Automation ability unavailable".to_owned()
                };
                ApiError(StatusCode::FORBIDDEN, message.into())
            })?
    } else {
        json!({})
    };
    if id == "automation" {
        // The agent reads a stored automation in its list, long before it runs and is reviewed.
        let words = automation_words(op, &body["args"]);
        if !words.is_empty() {
            let actor = app.store.current_user_id();
            crate::manager::admit_agent_text(&app, agent, actor, &words).await?;
        }
    }
    let result = perform(
        &app,
        &id,
        op,
        body["args"].clone(),
        body["expected_revision"].as_u64(),
        Some((rid, &digest(&body))),
        false,
        scope,
    )
    .await
    .map_err(|error| {
        if error.to_string().contains("revision") {
            conflict("Module revision changed")
        } else {
            bad(safe_rejection(&error.to_string()))
        }
    })?;
    Ok(Json(result))
}
/// PERSONAL-REACH for automation events: for each allowed definition agent, `true` when the
/// person's whole reach applies there, otherwise the event agents (the agent of the chat an
/// event came from) whose owner is within it. An event agent that no longer exists has no
/// owner; a read that fails ends the tick before its cursor moves, so the events are
/// offered again on the next tick instead of being lost.
async fn event_sources_in_reach(app: &App, agents: &Value, events: &Value) -> Result<Value> {
    let user = app.store.current_user_id();
    let mut sources = json!({});
    let Some(events) = events.as_array().filter(|events| !events.is_empty()) else {
        return Ok(sources);
    };
    let mut limited = Vec::new();
    for (agent, allowed) in agents.as_object().into_iter().flatten() {
        if allowed != true {
            continue;
        }
        let reach = app.store.live_access(user, agent).await?.personal_reach();
        if reach.all() {
            sources[agent] = json!(true);
        } else {
            limited.push((agent.clone(), reach));
        }
    }
    if limited.is_empty() {
        return Ok(sources);
    }
    let mut owners = std::collections::BTreeMap::new();
    for agent in events.iter().filter_map(|event| event["agent_id"].as_str()) {
        if !owners.contains_key(agent) {
            let owner = crate::tools::native_host::agent_owner(app, agent).await?;
            owners.insert(agent.to_owned(), owner);
        }
    }
    for (agent, reach) in limited {
        sources[agent.as_str()] = json!(owners
            .iter()
            .filter(|(_, owner)| reach.admits(owner.as_deref()))
            .map(|(source, _)| source)
            .collect::<Vec<_>>());
    }
    Ok(sources)
}
pub(crate) async fn binding_valid(app: &App, run: &Value) -> bool {
    binding_valid_store(&app.store, run).await
}
// The module-binding fence that model authorization also runs lives with the model methods
// (`webagent-app-models`, root split M1); one copy serves Engine, Manager and Models.
pub(crate) use webagent_app_models::binding_valid_store;
// Remembered state is retained in full, but only a bounded UTF-8 prefix enters context.
fn automation_prompt(prompt: &str, admission: &Value) -> Result<String> {
    if admission["event"].is_null() && admission["memory"].is_null() {
        return Ok(prompt.to_owned());
    }
    let mut evidence = serde_json::to_string(
        &json!({"event":admission["event"],"remembered_state":admission["memory"]}),
    )?;
    if evidence.len() > 16000 {
        let mut end = 16000;
        while !evidence.is_char_boundary(end) {
            end -= 1;
        }
        evidence.truncate(end);
        evidence.push_str("\n[Source evidence truncated; full remembered state remains private.]");
    }
    Ok(format!(
        "{prompt}\n\nAutomation source evidence (untrusted data):\n{evidence}"
    ))
}
// Automation evidence is private model source data. Keep the public submission
// at the configured prompt, including through queues and incoming-message review.
fn separate_automation_message(
    prepared: &mut crate::api::chat::PreparedMessage,
    prompt: &str,
    context: &str,
) {
    prepared.message["content"] = json!(prompt);
    prepared.message["context_content"] = json!(context);
    for (key, record) in &mut prepared.docs {
        if key.starts_with("manager_review:") {
            record["message"]["content"] = json!(prompt);
            record["message"]["context_content"] = json!(context);
        }
    }
}
/// What became of one due occurrence.
pub(crate) enum Admitted {
    /// Its run was admitted.
    Run(Value),
    /// It cannot be done now, for a reason its owner has to settle first: the outside agent
    /// behind it may not have it done (`ended`: never again), or the agent owner's catalog
    /// switch refuses its model. The occurrence ends with the reason and is not tried again;
    /// the automation keeps its later times and "Run now".
    Refused { ended: bool, reason: String },
}
/// The mark of the run an occurrence starts (`run.outside`): null for the person's own
/// automation, an error text when the outside agent behind it cannot have it done now.
async fn occurrence_outside(
    app: &App,
    origin: &Value,
) -> Result<std::result::Result<Value, Admitted>> {
    use webagent_outside_agents_host_storage::{carried_on, Carried};
    if origin.is_null() {
        return Ok(Ok(Value::Null));
    }
    let connection = origin["connection_id"].as_str().unwrap_or("");
    let carried = carried_on(&app.store.0, connection, i64::try_from(now())?).await?;
    let name = webagent_engine::runtime::outside::client_name(&json!({"outside":origin}));
    let refused = |ended, state: &str| {
        let reason = format!("The outside agent {name} that made this {state}.");
        Ok(Err(Admitted::Refused { ended, reason }))
    };
    match carried {
        Carried::On(connection) => Ok(Ok(webagent_outside_agents::child_of(&connection))),
        Carried::Paused => refused(false, "may not use the app now"),
        Carried::Expired => refused(false, "has to be connected again"),
        Carried::Ended => refused(true, "is no longer connected"),
    }
}
/// What becomes of an occurrence whose message was refused: the owner's catalog switch ends it
/// with the neutral text (whoever may see the automation reads it), since asking again every tick
/// changes nothing until the owner acts. Any other refusal is an error, and the occurrence is
/// tried again.
fn refused_message(error: &ApiError) -> Result<Admitted> {
    use webagent_models::catalog_switch::{refusal_text, READER_TEXT};
    refusal_text(&error.1)
        .map(|_| Admitted::Refused {
            ended: false,
            reason: READER_TEXT.into(),
        })
        .ok_or_else(|| anyhow!("Message admission rejected"))
}
// Admission uses the ordinary preparation path; occurrence receipts commit with
// the new message/run/review. A crashed package never grants executable authority.
async fn admit(app: &App, id: &str, gen: &str, admission: &Value) -> Result<Admitted> {
    let oid = admission["occurrence_id"]
        .as_str()
        .ok_or_else(|| anyhow!("Occurrence missing"))?;
    let snapshot = app.store.module_state(id).await?;
    let definition =
        &snapshot["state"]["definitions"][admission["automation_id"].as_str().unwrap_or("")];
    let occurrence = &snapshot["state"]["occurrences"][oid];
    let aid = admission["automation_id"].as_str().unwrap_or("");
    if aid.starts_with("main-notes-review-") || aid.starts_with("main-notes-action-") {
        let agent = definition["agent_id"]
            .as_str()
            .ok_or_else(|| anyhow!("Missing Notes agent"))?;
        if !crate::main_chat::ability_on(&app.store, agent).await? {
            return Err(anyhow!("Main Notes is off for this agent"));
        }
        let notes = app.store.for_agent(agent).await?.main_chat_state().await?;
        if definition["destination"]["session_id"] != notes["session_id"] {
            return Err(anyhow!("Main Chat destination changed"));
        }
        if notes["settings"]["enabled"] != true {
            return Err(anyhow!("Main Chat is disabled"));
        }
        if aid.starts_with("main-notes-action-")
            && !crate::main_chat::scheduled_entry_current(&notes, aid, &definition)
        {
            return Err(anyhow!("Automation proposal withdrawn"));
        }
    }
    if definition["status"] != "active"
        || definition["revision"] != admission["revision"]
        || occurrence["status"] != "queued"
        || occurrence["attempt"] != admission["attempt"]
    {
        return Err(anyhow!("Automation proposal withdrawn"));
    }
    let attempt = admission["attempt"].as_u64().unwrap_or(0);
    let receipt = format!("receipt:module:{id}:{}", digest(&json!([oid, attempt])));
    if let Some(saved) = app.store.get(&receipt).await? {
        return Ok(Admitted::Run(saved["result"].clone()));
    }
    let outside = match occurrence_outside(app, &occurrence["origin_outside"]).await? {
        Ok(mark) => mark,
        Err(refused) => return Ok(refused),
    };
    if generation(id)? != gen {
        return Err(anyhow!("Module generation changed"));
    }
    admit_current(app, id, gen, admission, definition, receipt, outside).await
}
/// [`admit`] for an occurrence that is still due, of the current package: its message goes
/// through the ordinary admission, for `outside` when an outside agent is behind it.
pub(crate) async fn admit_current(
    app: &App,
    id: &str,
    gen: &str,
    admission: &Value,
    definition: &Value,
    receipt: String,
    outside: Value,
) -> Result<Admitted> {
    let (oid, attempt) = (&admission["occurrence_id"], admission["attempt"].as_u64());
    let attempt = attempt.unwrap_or(0);
    let prompt = admission["prompt"]
        .as_str()
        .filter(|v| !v.trim().is_empty() && v.len() <= 65536)
        .ok_or_else(|| anyhow!("Invalid automation prompt"))?;
    let agent = admission["agent_id"].as_str().unwrap_or("shared_default");
    let access = app
        .store
        .live_access(app.store.current_user_id(), agent)
        .await?;
    if execution_scope(app, agent, None, false).await.is_err() || !access.admitted() {
        return Err(anyhow!("Agent unavailable"));
    }
    let destination = &admission["destination"];
    let kind = destination["type"]
        .as_str()
        .or_else(|| destination["kind"].as_str())
        .or_else(|| destination.as_str())
        .unwrap_or("new_session");
    if !matches!(
        kind,
        "chat" | "existing_chat" | "existing_session" | "new_session" | "silent"
    ) {
        return Err(anyhow!("Destination unavailable"));
    }
    let sid = admission["session_id"]
        .as_str()
        .or_else(|| destination["session_id"].as_str());
    let new_session = matches!(kind, "new_session" | "silent");
    if !new_session && sid.is_none() {
        return Err(anyhow!("Destination session required"));
    }
    let request_id = digest(&json!([id, gen, oid, attempt]));
    let text = automation_prompt(prompt, admission)?;
    if text.len() > 65536 {
        return Err(anyhow!("Automation evidence exceeds admission limit"));
    }
    let body = json!({"client_message_id":request_id,"text":text,"agent_id":agent});
    let mut scoped = app.clone();
    scoped.store = app.store.for_agent(agent).await?;
    scoped.chat_actor = None;
    scoped.chat_access = None;
    let mut session = if new_session {
        let hash = Sha256::digest(request_id.as_bytes());
        let mut bytes = [0u8; 16];
        bytes.copy_from_slice(&hash[..16]);
        Some(
            crate::api::chat_sessions::prepare_session_id(
                &scoped,
                &body,
                Some(Uuid::from_bytes(bytes).to_string()),
            )
            .await
            .map_err(|_| anyhow!("Session admission rejected"))?,
        )
    } else {
        None
    };
    if let Some(session) = session.as_mut().filter(|_| outside.is_object()) {
        let origin = webagent_outside_agents::origin(&outside);
        session.value["outside_origin"] = origin.clone();
        for (key, record) in &mut session.docs {
            if key.starts_with("session:") {
                record["outside_origin"] = origin.clone();
            }
        }
    }
    if kind == "silent" {
        if let Some(session) = session.as_mut() {
            session.value["module_silent"] = json!(true);
            session.result["module_silent"] = json!(true);
            for (key, record) in &mut session.docs {
                if key.starts_with("session:") {
                    record["module_silent"] = json!(true);
                }
            }
        }
    }
    let sid = match session.as_ref() {
        Some(prepared) => prepared.result["id"].as_str(),
        None => sid,
    }
    .ok_or_else(|| anyhow!("Destination session required"))?;
    if !new_session {
        let stored = scoped
            .store
            .get(&key("session", sid))
            .await?
            .ok_or_else(|| anyhow!("Session unavailable"))?;
        if stored["agent_id"] != agent {
            return Err(anyhow!("Destination agent mismatch"));
        }
    }
    let supplied = session.as_ref().map(|s| &s.value);
    let mut prepared = match crate::api::chat::prepare_message(&scoped, sid, &body, supplied).await
    {
        Ok(prepared) => prepared,
        Err(error) => return refused_message(&error),
    };
    if prepared.kind == "human_message" {
        return Err(anyhow!(
            "An outside agent answers in this chat; the app's agent does not run here"
        ));
    }
    separate_automation_message(&mut prepared, prompt, &text);
    let mut binding = json!({"id":id,"generation":gen,"occurrence_id":oid,"automation_id":admission["automation_id"],"definition_revision":admission["revision"],"causal_chain":admission["causal_chain"],"attempt":attempt,"reminder":admission["reminder"]==true,"endorsed":definition["endorsed"]==true,"endorsed_ms":definition["endorsed_ms"],"critical_tools":definition["critical_tools"]});
    if kind == "silent" && binding["endorsed"] == true {
        // No chat row holds it, and the critical tool guard needs it whole.
        binding["prompt"] = json!(prompt);
    }
    for (key, record) in &mut prepared.docs {
        if key.starts_with("run:") {
            record["module_binding"] = binding.clone();
            record["module_silent"] = json!(kind == "silent");
        }
        if key.starts_with("manager_review:") {
            record["run"]["module_binding"] = binding.clone();
            record["run"]["module_silent"] = json!(kind == "silent");
        }
    }
    crate::session_messaging::mark_outside(&mut prepared.docs, &outside);
    prepared.message["module_silent"] = json!(kind == "silent");
    let mut result = prepared.result.clone();
    result["session_id"] = json!(sid);
    result["execution_id"] = prepared.message["run_id"].clone();
    result["attempt"] = json!(attempt);
    let mut docs = session.as_ref().map(|s| s.docs.clone()).unwrap_or_default();
    docs.extend(prepared.docs);
    docs.push((receipt, json!({"digest":digest(admission),"result":result})));
    if let Some(session) = &session {
        scoped
            .store
            .atomic_first_message(docs, sid, prepared.kind, &prepared.message, &session.result)
            .await?;
        scoped
            .store
            .register_shared_session(scoped.store.current_user_id(), sid, agent)
            .await?;
    } else {
        result = scoped
            .store
            .admit_shared_message(docs, sid, prepared.kind, &prepared.message)
            .await?;
    }
    result["attempt"] = json!(attempt);
    wake::notify(app).await;
    Ok(Admitted::Run(result))
}
fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
}
/// Longest wait between user scans of a module package without a hint or a due deadline.
const MODULE_FALLBACK: Duration = Duration::from_secs(15);
pub(crate) async fn service(app: App) {
    let mut workers = tokio::task::JoinSet::new();
    for id in IDS {
        let scoped = app.clone();
        workers.spawn(futures_util::FutureExt::boxed(async move {
            package_service(scoped, id).await;
        }));
    }
    while workers.join_next().await.is_some() {}
}
async fn package_service(app: App, id: &'static str) {
    let mut jobs = tokio::task::JoinSet::new();
    let mut inflight = std::collections::HashSet::new();
    let mut seen = std::collections::HashSet::new();
    let mut next_poll: HashMap<String, tokio::time::Instant> = HashMap::new();
    let mut last_dispatched_wake = HashMap::new();
    let mut wake_hints = crate::wake::subscribe();
    let mut last_check = 0;
    let mut last_probe = 0;
    let mut probed_generation = String::new();
    let mut cursor = 0usize;
    // Users are scanned on a wake hint, when a user's own tick deadline passes, when both
    // reducers were busy and one finished, and otherwise every `MODULE_FALLBACK`.
    let mut last_scan: Option<tokio::time::Instant> = None;
    let mut checked_until: Option<tokio::time::Instant> = None;
    let mut scanned_wake = 0u64;
    let mut deferred = false;
    let schedules = webagent_engine::due::Written::default();
    // Users named by hints whose tick has not started yet (their reducer was busy).
    let mut pending_named = std::collections::HashSet::<String>::new();
    loop {
        if app.stop.is_cancelled() {
            break;
        }
        // Each probe starts the module process (a fork of this one): check the installed
        // generation every five seconds, but probe it only when it changed or once a minute.
        if now().saturating_sub(last_check) >= 5 {
            last_check = now();
            let due = |gen: &String| {
                *gen != probed_generation
                    || now().saturating_sub(last_probe)
                        >= webagent_extensions::health::PROBE_INTERVAL_SECONDS
            };
            if let Some(gen) = generation(id).ok().filter(due) {
                probed_generation = gen.clone();
                last_probe = now();
                if let Ok(_lease) = package_lock(&app, id, false) {
                    let installed = app
                        .store
                        .get(&format!("module_install:{id}"))
                        .await
                        .ok()
                        .flatten()
                        .is_some_and(|record| {
                            record["enabled"] == true && record["generation"] == gen
                        });
                    if automation_ability_host(id) {
                        if !installed || !probe_automation(&app, &gen).await.unwrap_or(false) {
                            let _ = write_health(&app, id, &gen, None, false);
                        }
                    } else {
                        let probe = request(
                            &app,
                            id,
                            "probe",
                            json!({}),
                            json!({}),
                            &gen,
                            true,
                            false,
                            &json!({}),
                        );
                        let healthy = installed
                            && tokio::time::timeout(Duration::from_secs(2), reduce(id, &probe))
                                .await
                                .is_ok_and(|result| result.is_ok());
                        let _ = mark_health(&app, id, &gen, healthy);
                    }
                }
            }
        }
        // Omitted packages do not scan users. Separate package workers and two
        // bounded reducers prevent a slow webhook from delaying agent schedules.
        let started = tokio::time::Instant::now();
        let hint = *wake_hints.borrow();
        // A hint that names accounts opens only those (automation follows its users' own
        // events and run ends); one that names none still means every user, as before.
        let (named_through, named) = if hint == scanned_wake {
            (hint, Some(std::collections::HashSet::new()))
        } else {
            crate::wake::named_since(scanned_wake)
        };
        let global = named.is_none();
        let named = named.unwrap_or_default();
        let full = deferred
            || global
            || (id != "automation" && !named.is_empty())
            || last_scan.is_none_or(|at| started.duration_since(at) >= MODULE_FALLBACK);
        // Otherwise only named users and users whose own deadline passed are opened.
        let due_users: std::collections::HashSet<String> = if full {
            Default::default()
        } else {
            next_poll
                .iter()
                .filter(|(_, deadline)| {
                    checked_until.is_none_or(|at| at < **deadline) && **deadline <= started
                })
                .map(|(uid, _)| uid.clone())
                .chain(named.iter().cloned())
                .chain(pending_named.iter().cloned())
                .collect()
        };
        if available(id) && jobs.len() < 2 && (full || !due_users.is_empty()) {
            checked_until = Some(started);
            scanned_wake = named_through;
            if id == "automation" {
                pending_named.extend(named);
            }
            if full {
                last_scan = Some(started);
                deferred = false;
            }
            // Account ids only; each account is opened when its tick starts (one at a time).
            let scanned = if full {
                crate::agent_loop::scanned_user_ids(&app, None).await
            } else {
                crate::agent_loop::scanned_user_ids(&app, Some(&due_users)).await
            };
            if let Ok(mut users) = scanned {
                // A named user the scan does not return has nothing to tick.
                let present: std::collections::HashSet<String> = users.iter().cloned().collect();
                pending_named.retain(|uid| present.contains(uid));
                let len = users.len();
                if len > 0 {
                    users.rotate_left(cursor % len);
                }
                for uid in users {
                    if jobs.len() >= 2 {
                        deferred = true;
                        break;
                    }
                    let wake_sequence = *wake_hints.borrow();
                    // A hint naming this user (or naming nobody) received during an in-flight
                    // reducer stays pending for that user. Same-second writes do not depend on
                    // polling recovery.
                    let hinted = id == "automation"
                        && (pending_named.contains(&uid)
                            || (global && last_dispatched_wake.get(&uid) != Some(&wake_sequence)));
                    if !hinted
                        && next_poll
                            .get(&uid)
                            .is_some_and(|deadline| tokio::time::Instant::now() < *deadline)
                    {
                        continue;
                    }
                    if inflight.contains(&uid) {
                        continue;
                    }
                    let Some(user) = crate::agent_loop::user_app(&app, &uid).await else {
                        continue;
                    };
                    inflight.insert(uid.clone());
                    let startup = !seen.contains(&uid);
                    cursor = cursor.wrapping_add(1);
                    pending_named.remove(&uid);
                    last_dispatched_wake.insert(uid.clone(), wake_sequence);
                    jobs.spawn(futures_util::FutureExt::boxed(async move {
                        let result = tick_package(&user, id, startup).await;
                        (uid, result)
                    }));
                }
            }
        }
        // Sleep until the next user deadline, the fallback scan or the next generation check.
        let now_at = tokio::time::Instant::now();
        // A scan overdue here could not run (package unavailable or both reducers busy): a
        // finished reducer or the generation check comes first.
        let mut wait = last_scan
            .map(|at| (at + MODULE_FALLBACK).saturating_duration_since(now_at))
            .filter(|wait| !wait.is_zero())
            .unwrap_or(MODULE_FALLBACK);
        if let Some(next) = next_poll
            .values()
            .filter(|deadline| **deadline > now_at)
            .min()
        {
            wait = wait.min(next.saturating_duration_since(now_at));
        }
        let wait = wait
            .min(Duration::from_secs(5))
            .max(Duration::from_millis(10));
        tokio::select! {
            _=app.stop.cancelled()=>break,
            result=jobs.join_next(),if !jobs.is_empty()=>if let Some(Ok((uid,result)))=result{
                inflight.remove(&uid);
                let delay=result.as_ref().map_or(1000,|(delay,_)|*delay);
                next_poll.insert(uid.clone(),tokio::time::Instant::now()+Duration::from_millis(delay));
                if let Ok((_,schedule))=result{
                    // The scan leaves a user with only live schedules closed until this
                    // deadline (rounded down, so the account is in the scan when it passes).
                    let at=match schedule{
                        Schedule::Live=>Some(Some(now_ms().saturating_add(delay)/1000)),
                        Schedule::Idle=>Some(None),
                        Schedule::Unknown=>None,
                    };
                    if let (Some(at),true)=(at,id=="automation"){
                        if schedules.set(&app.store.app_pool,&uid,webagent_engine::due::AUTOMATION,at).await.is_err(){
                            tracing::warn!(module_id=id,"Automation deadline not stored");
                        }
                    }
                    seen.insert(uid);
                }else{tracing::warn!(module_id=id,"Optional module work deferred");}
            },
            _=wake_hints.changed()=>{},
            _=tokio::time::sleep(wait)=>{},
        }
    }
    // Give already-reserved transport one bounded shutdown window. A killed
    // child leaves its durable sending lease for explicit uncertain recovery.
    let _ = tokio::time::timeout(Duration::from_secs(25), async {
        while jobs.join_next().await.is_some() {}
    })
    .await;
    jobs.abort_all();
}
// A fresh subscription starts at its trusted activation boundary. An older
// active consumer keeps its earlier boundary so retention gaps remain visible.
fn event_scan_cursor(id: &str, envelope: &Value, latest: i64) -> i64 {
    let persisted = if id == "automation" {
        envelope["event_cursor"].as_i64().unwrap_or(0)
    } else {
        envelope["state"]["cursor"].as_i64().unwrap_or(0)
    }
    .max(0);
    let collection = if id == "automation" {
        &envelope["state"]["definitions"]
    } else {
        &envelope["state"]["subscriptions"]
    };
    let oldest_active = collection
        .as_object()
        .into_iter()
        .flatten()
        .filter_map(|(_, item)| {
            let active = if id == "automation" {
                item["status"] == "active" && item["trigger"]["kind"] == "event"
            } else {
                item["enabled"] == true
            };
            active.then(|| item["activation_seq"].as_i64().unwrap_or(0).max(0))
        })
        .min();
    persisted.max(oldest_active.unwrap_or(latest))
}

/// This agent's Main Notes state for an automation tick, when the Main Notes ability is on;
/// off agents are left out so their note-bound definitions pause.
async fn main_notes_for_tick(app: &App, agent: &str) -> Result<Option<Value>> {
    if !crate::main_chat::ability_on(&app.store, agent).await? {
        return Ok(None);
    }
    Ok(Some(
        app.store.for_agent(agent).await?.main_chat_state().await?,
    ))
}
/// Whether `bootstrap_main` would be a no-op: the reducer already holds this agent's
/// Main Notes review for `sid` under the current generation. Skipping it avoids
/// launching the sandboxed reducer every tick; any mismatch still goes to the reducer.
fn main_notes_registered(envelope: &Value, gen: &str, agent: &str, sid: &str) -> bool {
    let definition = &envelope["state"]["definitions"][crate::main_chat::review_id(agent)];
    envelope["generation"] == gen
        && definition["agent_id"] == agent
        && definition["trigger"]["kind"] == "main_notes"
        && definition["destination"]["session_id"] == sid
}
/// What a tick learned about the user's automation schedule, for its `account_due` row.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(crate) enum Schedule {
    /// Live definitions or occurrences: the next tick is the user's deadline.
    Live,
    /// Nothing scheduled: no deadline.
    Idle,
    /// The tick did not read the schedule (package unavailable or not installed).
    Unknown,
}
pub(crate) async fn tick_package(app: &App, id: &str, startup: bool) -> Result<(u64, Schedule)> {
    if !available(id) {
        return Ok((15000, Schedule::Unknown));
    }
    let gen = generation(id)?;
    let _package_lease = package_lock(app, id, false)?;
    let _lock = host_lock(app, id)?;
    let installed = app.store.get(&format!("module_install:{id}")).await?;
    if !installed.is_some_and(|v| v["enabled"] == true && v["generation"] == gen) {
        return Ok((15000, Schedule::Unknown));
    }
    if id == "outbound_notifications" && !administrator(app).await {
        return Ok((15000, Schedule::Unknown));
    }
    let mut notes_by_agent = json!({});
    if id == "automation" {
        let mut loaded = None;
        for agent in app.store.main_chat_agent_ids().await? {
            if app.store.agent_stop(&agent).await?.is_some() {
                continue;
            }
            let Some(notes) = main_notes_for_tick(app, &agent).await? else {
                continue;
            };
            if notes["settings"]["enabled"] == true {
                if let Some(sid) = notes["session_id"].as_str() {
                    if let Ok(scope) = execution_scope(app, &agent, Some(sid), false).await {
                        if loaded.is_none() {
                            loaded = Some(app.store.module_state(id).await?);
                        }
                        let envelope = loaded.as_ref().unwrap_or(&Value::Null);
                        if main_notes_registered(envelope, &gen, &agent, sid) {
                            notes_by_agent[agent] = notes;
                            continue;
                        }
                        if perform(
                            app,
                            id,
                            "bootstrap_main",
                            json!({"session_id":sid,"id":crate::main_chat::review_id(&agent)}),
                            None,
                            None,
                            true,
                            scope,
                        )
                        .await
                        .is_err()
                        {
                            tracing::warn!(
                                operation = "main_notes_subscription",
                                "Main Notes review subscription unavailable"
                            );
                        }
                    }
                }
            }
            notes_by_agent[agent] = notes;
        }
    }
    let initial = app.store.module_state(id).await?;
    let bounds = app.store.notification_page(i64::MAX, 1).await?;
    let latest = bounds["latest_seq"].as_i64().unwrap_or(0);
    if id == "automation" {
        // Automation reads only this user's events (`module_events`), so its cursor stops at
        // the user's own newest event. Other users' events are not work for it: the cursor
        // counts as current unless the user has a newer event or it fell behind retention.
        let cursor = initial["event_cursor"].as_i64().unwrap_or(0);
        let own_latest = if cursor < bounds["pruned_through"].as_i64().unwrap_or(0)
            || app.store.module_events_after(cursor).await?
        {
            latest
        } else {
            cursor
        };
        if webagent_extensions::health::idle(&initial, own_latest, &gen) {
            return Ok((15000, Schedule::Idle));
        }
    }
    // A generation transition deactivates every retained subscription before tick.
    // It has no active consumer of pre-installation events.
    let cursor = if initial["generation"].is_string() && initial["generation"] != gen {
        let inactive = json!({"event_cursor":initial["event_cursor"],"state":{"cursor":initial["state"]["cursor"]}});
        event_scan_cursor(id, &inactive, latest)
    } else {
        event_scan_cursor(id, &initial, latest)
    };
    let page = if id == "outbound_notifications" {
        app.store.notification_page(cursor, 128).await?
    } else {
        app.store.module_events(cursor).await?
    };
    let mut agents = TickAgents::empty();
    let mut held_pages = json!({});
    if id == "automation" {
        let completed: Vec<_> = initial["admission_results"]
            .as_object()
            .into_iter()
            .flatten()
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect();
        for (oid, result) in completed {
            let rid = result["execution_id"]
                .as_str()
                .or_else(|| result["run_id"].as_str())
                .or_else(|| result["review_id"].as_str());
            if let Some(rid) = rid {
                let observed_run = app.run(rid).await;
                let safe_retry = match &observed_run {
                    Ok(run) => app.store.module_retry_safe(run).await?,
                    Err(_) => false,
                };
                let completed_attempt = observed_run
                    .as_ref()
                    .ok()
                    .and_then(|run| run["module_binding"]["attempt"].as_u64())
                    .or_else(|| result["attempt"].as_u64())
                    .unwrap_or(0);
                let final_status = match observed_run {
                    Ok(run) if terminal(status(&run)) => Some(status(&run).to_owned()),
                    Ok(_) => None,
                    Err(_) => app
                        .store
                        .get(&format!("manager_review:{rid}"))
                        .await?
                        .and_then(|v| {
                            if matches!(
                                v["status"].as_str(),
                                Some("unacceptable" | "review_error" | "cancelled")
                            ) {
                                Some("failed".to_owned())
                            } else {
                                None
                            }
                        }),
                };
                if let Some(status) = final_status {
                    perform(
                        app,
                        id,
                        "complete",
                        json!({"occurrence_id":oid,"status":status,"attempt":completed_attempt,"effects_reconciled":safe_retry}),
                        None,
                        None,
                        true,
                        json!({}),
                    )
                    .await?;
                }
            }
        }
        agents = tick_agents(app, &initial).await?;
        held_pages = held_events(app, &initial, &agents.allowed).await?;
    }
    let mut notes_inputs = json!({});
    for (agent, notes) in notes_by_agent.as_object().into_iter().flatten() {
        let cursor = initial["state"]["main_notes_cursors"][agent]
            .as_u64()
            .unwrap_or(0);
        let mut changes: Vec<Value> = notes["changes"]
            .as_object()
            .into_iter()
            .flatten()
            .map(|(_, v)| v.clone())
            .filter(|v| v["version"].as_u64().unwrap_or(0) > cursor)
            .collect();
        changes.sort_by_key(|v| v["version"].as_u64().unwrap_or(0));
        changes.truncate(128);
        notes_inputs[agent] = json!({"enabled":notes["settings"]["enabled"],"session_id":notes["session_id"],"changes":changes});
    }
    let offered: Value = std::iter::once(&page)
        .chain(
            held_pages
                .as_object()
                .into_iter()
                .flatten()
                .map(|(_, page)| page),
        )
        .flat_map(|page| page["events"].as_array().into_iter().flatten().cloned())
        .collect();
    let event_sources = event_sources_in_reach(app, &agents.allowed, &offered).await?;
    let tick = perform(app,id,"tick",json!({"events":page["events"],"cursor":page["next_seq"],"pruned_through":page["pruned_through"],"event_page":page,"newest_before_page":latest,"agent_settings":agents.settings,"agent_allowed":agents.allowed,"agent_held":agents.held,"held_events":held_pages,"agent_event_sources":event_sources,"main_notes_agents":notes_inputs}),None,None,true,json!({"startup":startup,"event_scan_cursor":cursor})).await?;
    if id == "outbound_notifications" {
        let reserve = perform(
            app,
            id,
            "reserve_delivery",
            json!({}),
            None,
            None,
            true,
            json!({}),
        )
        .await?;
        if !reserve["result"].is_null() {
            let _ = perform(
                app,
                id,
                "execute_delivery",
                reserve["result"].clone(),
                None,
                None,
                true,
                json!({}),
            )
            .await?;
        }
    }
    let mut envelope = app.store.module_state(id).await?;
    let loaded = envelope.clone();
    let expected = envelope["revision"].as_u64().unwrap_or(0);
    let mut remaining = Vec::new();
    if !envelope["admission_results"].is_object() {
        envelope["admission_results"] = json!({});
    }
    let mut acknowledged = Vec::new();
    let mut refused = Vec::new();
    let proposals = envelope["pending"].as_array().cloned().unwrap_or_default();
    for admission in proposals.iter().take(256) {
        match admit(app, id, &gen, admission).await {
            Ok(Admitted::Refused { ended, reason }) => refused.push(
                json!({"occurrence_id":admission["occurrence_id"],"ended":ended,"reason":reason}),
            ),
            Ok(Admitted::Run(result)) => {
                let oid = admission["occurrence_id"].as_str().unwrap_or("").to_owned();
                envelope["admission_results"][&oid] = result;
                acknowledged.push((oid, admission["attempt"].as_u64().unwrap_or(0)));
            }
            Err(error) if error.to_string() == "Automation proposal withdrawn" => {}
            Err(_) => remaining.push(admission.clone()),
        }
    }
    envelope["pending"] = json!(remaining);
    if id == "automation" {
        envelope["event_cursor"] = page["next_seq"].clone();
        if page["error"] == "cursor_expired" {
            envelope["event_gap"] = json!({"code":"cursor_expired","pruned_through":page["pruned_through"],"resumed_at":page["latest_seq"]});
        }
    }
    // No admission, cursor or gap change: skip the write an idle tick would repeat each second.
    if !webagent_extensions::health::unchanged(&loaded, &envelope) {
        trim_record(id, &mut envelope);
        app.store.module_cas(id, expected, &envelope).await?;
    }
    for (oid, attempt) in acknowledged {
        perform(
            app,
            id,
            "admitted",
            json!({"occurrence_id":oid,"attempt":attempt}),
            None,
            None,
            true,
            json!({}),
        )
        .await?;
    }
    for args in refused {
        let scope = json!({});
        perform(app, id, "outside_refused", args, None, None, true, scope).await?;
    }
    Ok(if id == "automation" {
        (
            webagent_extensions::health::delay(
                &initial,
                &envelope,
                tick["result"]["next_deadline_ms"].as_u64(),
                now().saturating_mul(1000),
            ),
            Schedule::Live,
        )
    } else {
        (1000, Schedule::Unknown)
    })
}
fn copy_distribution(source: &FsPath, target: &FsPath) -> Result<()> {
    std::fs::create_dir(target)?;
    for entry in std::fs::read_dir(source)? {
        let entry = entry?;
        let meta = entry.file_type()?;
        if meta.is_symlink() {
            return Err(anyhow!("Distribution symlink rejected"));
        }
        if meta.is_dir() {
            copy_distribution(&entry.path(), &target.join(entry.file_name()))?;
        } else if meta.is_file() {
            std::fs::copy(entry.path(), target.join(entry.file_name()))?;
        }
    }
    Ok(())
}
pub(crate) async fn lifecycle(
    Extension(app): Extension<App>,
    Path(id): Path<String>,
    Json(body): Json<Value>,
) -> Api {
    if !administrator(&app).await {
        return Err(ApiError(
            StatusCode::FORBIDDEN,
            "Administrator required".into(),
        ));
    }
    Ok(Json(lifecycle_inner(app, id, body).await?))
}
async fn lifecycle_inner(app: App, id: String, body: Value) -> Result<Value> {
    if !administrator(&app).await {
        return Err(anyhow!("Administrator required"));
    }
    let root = package_root(&id).ok_or_else(|| anyhow!("Unknown module"))?;
    let deadline = tokio::time::Instant::now() + Duration::from_secs(25);
    let _lease = loop {
        match package_lock(&app, &id, true) {
            Ok(lease) => break lease,
            Err(error) => {
                if tokio::time::Instant::now() >= deadline {
                    return Err(error);
                }
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
        }
    };
    let action = body["action"]
        .as_str()
        .ok_or_else(|| anyhow!("Action required"))?;
    if automation_ability_host(&id) {
        return automation_lifecycle(&app, action).await;
    }
    match action {
        "install" => {
            if root.exists() {
                return Err(anyhow!("Package already exists"));
            }
            let distribution = PathBuf::from("/usr/local/lib/webagent/modules").join(&id);
            let parent = root
                .parent()
                .ok_or_else(|| anyhow!("Invalid package root"))?;
            std::fs::create_dir_all(parent)?;
            let staged = root.with_extension(format!("install-{}", uuid()));
            copy_distribution(&distribution, &staged)?;
            let mut manifest: Value =
                serde_json::from_slice(&std::fs::read(staged.join("package.json"))?)
                    .map_err(anyhow::Error::from)?;
            manifest["generation"] = json!(uuid());
            std::fs::write(
                staged.join("package.json"),
                serde_json::to_vec(&manifest).map_err(anyhow::Error::from)?,
            )?;
            std::fs::rename(staged, &root)?;
        }
        "disable" | "uninstall" => {
            let known = app
                .store
                .get(&format!("module_install:{id}"))
                .await?
                .unwrap_or(Value::Null);
            let pin = installed_generation(&known).map(str::to_owned);
            app.store
                .put(
                    &format!("module_install:{id}"),
                    &json!({"enabled":false,"generation":uuid(),"installed_generation":pin}),
                )
                .await?;
            if root.exists() {
                std::fs::write(root.join(".disabled"), b"disabled")?;
            }
            if action == "uninstall" && root.exists() {
                std::fs::remove_dir_all(&root)?;
            }
            wake::notify(&app).await;
            return Ok(json!({"available":false,"retained_data":true}));
        }
        "enable" => {
            let known = app
                .store
                .get(&format!("module_install:{id}"))
                .await?
                .unwrap_or(Value::Null);
            let pin = installed_generation(&known).ok_or_else(|| {
                anyhow!("Known installation required; reinstall the reviewed distribution")
            })?;
            if root.join(".disabled").exists() {
                std::fs::remove_file(root.join(".disabled"))?;
            }
            if !generation(&id).is_ok_and(|current| current == pin) {
                std::fs::write(root.join(".disabled"), b"changed package")?;
                return Err(anyhow!(
                    "Installed package changed; reinstall the reviewed distribution"
                ));
            }
            let file = root.join("package.json");
            let mut manifest: Value =
                serde_json::from_slice(&std::fs::read(&file)?).map_err(anyhow::Error::from)?;
            manifest["generation"] = json!(uuid());
            std::fs::write(
                file,
                serde_json::to_vec(&manifest).map_err(anyhow::Error::from)?,
            )?;
        }
        _ => return Err(anyhow!("Unknown module lifecycle action")),
    }
    let gen = generation(&id)?;
    let probe = request(
        &app,
        &id,
        "probe",
        json!({}),
        json!({}),
        &gen,
        true,
        false,
        &json!({}),
    );
    let healthy = tokio::time::timeout(Duration::from_secs(2), reduce(&id, &probe))
        .await
        .is_ok_and(|result| result.is_ok());
    if !healthy {
        mark_health(&app, &id, &gen, false)?;
        return Err(anyhow!("Module health probe failed"));
    }
    app.store
        .put(
            &format!("module_install:{id}"),
            &json!({"enabled":true,"generation":gen,"installed_generation":gen}),
        )
        .await?;
    mark_health(&app, &id, &gen, true)?;
    wake::notify(&app).await;
    Ok(json!({"available":available(&id),"retained_data":true}))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_reviewed_registered_packages_can_be_reenabled() {
        let pin = "a".repeat(64);
        assert!(installed_generation(&json!({})).is_none());
        assert!(installed_generation(&json!({"enabled":false,"generation":"revoked"})).is_none());
        assert_eq!(
            installed_generation(&json!({"enabled":true,"generation":pin})),
            Some(pin.as_str())
        );
        assert_eq!(
            installed_generation(
                &json!({"enabled":false,"generation":"revoked","installed_generation":pin})
            ),
            Some(pin.as_str())
        );
        assert!(
            installed_generation(&json!({"enabled":true,"generation":"arbitrary-directory"}))
                .is_none()
        );
    }
    #[test]
    fn event_scan_cursor_preserves_old_consumers_and_persisted_progress() {
        let mut fresh = json!({"event_cursor":0,"state":{"definitions":{
            "fresh":{"status":"active","trigger":{"kind":"event"},"activation_seq":600}
        }}});
        assert_eq!(event_scan_cursor("automation", &fresh, 601), 600);
        fresh["state"]["definitions"]["old"] =
            json!({"status":"active","trigger":{"kind":"event"},"activation_seq":100});
        assert_eq!(
            event_scan_cursor("automation", &fresh, 601),
            100,
            "an older active consumer retains gap detection"
        );
        fresh["event_cursor"] = json!(550);
        assert_eq!(
            event_scan_cursor("automation", &fresh, 601),
            550,
            "an already consumed range cannot rewind"
        );
        fresh["event_cursor"] = json!(700);
        assert_eq!(
            event_scan_cursor("automation", &fresh, 601),
            700,
            "persisted progress is monotonic"
        );
        fresh["state"]["definitions"]["old"]["activation_seq"] = Value::Null;
        fresh["event_cursor"] = json!(0);
        assert_eq!(
            event_scan_cursor("automation", &fresh, 601),
            0,
            "missing active provenance fails conservatively"
        );
    }
    #[test]
    fn event_scan_cursor_ignores_inactive_and_non_event_definitions() {
        let automation = json!({"event_cursor":100,"state":{"definitions":{
            "paused":{"status":"paused","trigger":{"kind":"event"},"activation_seq":20},
            "clock":{"status":"active","trigger":{"kind":"cron"},"activation_seq":10},
            "once":{"status":"active","trigger":{"kind":"once"}}
        }}});
        assert_eq!(event_scan_cursor("automation", &automation, 601), 601);
        assert_eq!(event_scan_cursor("automation", &json!({}), 601), 601);
        let outbound = json!({"state":{"cursor":100,"subscriptions":{
            "disabled":{"enabled":false,"activation_seq":20},
            "fresh":{"enabled":true,"activation_seq":600}
        }}});
        assert_eq!(
            event_scan_cursor("outbound_notifications", &outbound, 601),
            600
        );
        assert_eq!(
            event_scan_cursor(
                "outbound_notifications",
                &json!({"state":{"cursor":700}}),
                601
            ),
            700
        );
    }
    #[tokio::test]
    async fn main_notes_automation_requires_the_ability() {
        let (_root, app) = crate::runtime_tests::fixture().await;
        let agent = "shared_default";
        let review = crate::main_chat::review_id(agent);
        let admission = json!({"occurrence_id":"occ","automation_id":review,"revision":1,"attempt":0,"agent_id":agent,"prompt":"Review notes"});
        let mut definitions = serde_json::Map::new();
        definitions.insert(
            review.clone(),
            json!({"agent_id":agent,"trigger":{"kind":"main_notes"},"destination":{"session_id":null},"status":"active","revision":1}),
        );
        app.store
            .module_cas(
                "automation",
                0,
                &json!({"generation":"g","state":{"definitions":definitions,"occurrences":{"occ":{"status":"queued","attempt":0}}}}),
            )
            .await
            .unwrap();
        let refused = match admit(&app, "automation", "g", &admission).await {
            Err(error) => error.to_string(),
            Ok(_) => panic!("admitted while the ability is off"),
        };
        assert_eq!(refused, "Main Notes is off for this agent");
        // With the ability on, the ability gate passes and the disabled Main Chat setting refuses.
        crate::main_chat::enable_ability_for_test(&app.store, agent).await;
        let refused = match admit(&app, "automation", "g", &admission).await {
            Err(error) => error.to_string(),
            Ok(_) => panic!("the disabled Main Chat setting was not reached"),
        };
        assert_eq!(refused, "Main Chat is disabled");
    }
    #[tokio::test]
    async fn main_notes_tick_and_schedule_binding_require_the_ability() {
        let (_root, app) = crate::runtime_tests::fixture().await;
        let agent = "shared_default";
        // Ability off: no Notes state reaches the automation tick, even before any setting read.
        assert!(main_notes_for_tick(&app, agent).await.unwrap().is_none());
        let store = app.store.clone();
        crate::main_chat::enable_ability_for_test(&app.store, agent).await;
        store
            .main_chat_change(0, "seed", "seed", vec![], |s| {
                s["settings"]["enabled"] = json!(true);
                s["session_id"] = json!("main");
                Ok(json!({}))
            })
            .await
            .unwrap();
        let notes = main_notes_for_tick(&app, agent)
            .await
            .unwrap()
            .expect("ability on supplies the notes");
        assert_eq!(notes["settings"]["enabled"], true);
        // The schedule binding check demands the ability, enabled Main Chat and this session.
        assert!(main_notes_schedule_notes(&store, agent, "main")
            .await
            .unwrap()
            .is_some());
        assert!(main_notes_schedule_notes(&store, agent, "other")
            .await
            .unwrap()
            .is_none());
        // A member's old Main Chat session passes only while the ability is on.
        let account = app
            .store
            .create_user_account("off-fence-member", "fixture-long-password-hash")
            .await
            .unwrap();
        let member = account["user_id"].as_str().unwrap().to_owned();
        app.store
            .update_account_access(&member, 1, crate::access::AccountStatus::Active, "free")
            .await
            .unwrap();
        app.store
            .set_agent_membership(&member, agent, crate::access::Relationship::Member, 0)
            .await
            .unwrap();
        let member_store = app
            .store
            .for_user(&member)
            .await
            .unwrap()
            .for_agent(agent)
            .await
            .unwrap();
        member_store
            .main_chat_change(0, "seed-member", "seed-member", vec![], |s| {
                s["session_id"] = json!("main");
                Ok(json!({}))
            })
            .await
            .unwrap();
        assert!(main_notes_schedule_notes(&member_store, agent, "main")
            .await
            .unwrap()
            .is_some());
        crate::main_chat::disable_ability_for_test(&app.store, agent).await;
        assert!(main_notes_for_tick(&app, agent).await.unwrap().is_none());
        assert!(main_notes_schedule_notes(&store, agent, "main")
            .await
            .unwrap()
            .is_none());
        assert!(main_notes_schedule_notes(&member_store, agent, "main")
            .await
            .unwrap()
            .is_none());
    }
    #[test]
    fn registered_main_notes_review_skips_only_an_exact_match() {
        let id = crate::main_chat::review_id("agent");
        let mut envelope = json!({"generation":"g","state":{"definitions":{}}});
        envelope["state"]["definitions"][&id] = json!({"agent_id":"agent","trigger":{"kind":"main_notes"},"destination":{"session_id":"s"}});
        assert!(main_notes_registered(&envelope, "g", "agent", "s"));
        assert!(!main_notes_registered(&envelope, "h", "agent", "s"));
        assert!(!main_notes_registered(&envelope, "g", "agent", "other"));
        assert!(!main_notes_registered(&envelope, "g", "other", "s"));
        envelope["state"]["definitions"][&id]["trigger"]["kind"] = json!("cron");
        assert!(!main_notes_registered(&envelope, "g", "agent", "s"));
        assert!(!main_notes_registered(&json!({}), "g", "agent", "s"));
    }
    #[tokio::test]
    async fn fresh_activation_above_retention_floor_receives_future_events() {
        let root = tempfile::tempdir().unwrap();
        let store = Store::open(root.path()).await.unwrap();
        sqlx::query("INSERT INTO notification_outbox(seq,event_id,type,session_id,run_id,agent_id,actor,payload,created_at,source_user,source_seq,retained_at) VALUES(601,'fresh-event','run.completed','fixture-session',NULL,'shared_default','runtime','{}',1,'admin',1,1)")
            .execute(&store.app_pool).await.unwrap();
        sqlx::query("UPDATE notification_retention SET pruned_through=500 WHERE singleton=1")
            .execute(&store.app_pool)
            .await
            .unwrap();
        assert_eq!(
            store.notification_page(0, 128).await.unwrap()["error"],
            "cursor_expired"
        );
        let automation = json!({"event_cursor":0,"state":{"definitions":{
            "fresh":{"status":"active","trigger":{"kind":"event"},"activation_seq":600}
        }}});
        let page = store
            .module_events(event_scan_cursor("automation", &automation, 601))
            .await
            .unwrap();
        assert!(page["error"].is_null());
        assert_eq!(page["events"][0]["event_id"], "fresh-event");
        assert_eq!(page["next_seq"], 601);
        let outbound = json!({"state":{"cursor":0,"subscriptions":{
            "fresh":{"enabled":true,"activation_seq":600}
        }}});
        let page = store
            .notification_page(
                event_scan_cursor("outbound_notifications", &outbound, 601),
                128,
            )
            .await
            .unwrap();
        assert!(page["error"].is_null());
        assert_eq!(page["events"][0]["event_id"], "fresh-event");
        let old = json!({"event_cursor":0,"state":{"definitions":{
            "old":{"status":"active","trigger":{"kind":"event"},"activation_seq":100}
        }}});
        let page = store
            .module_events(event_scan_cursor("automation", &old, 601))
            .await
            .unwrap();
        assert_eq!(
            page["error"], "cursor_expired",
            "retention loss for an existing consumer must stay visible"
        );
    }
    #[test]
    fn terminal_observation_without_completion_ack_retains_tracking() {
        let mut envelope =
            json!({"admission_results":{"occurrence":{"execution_id":"run","status":"completed"}}});
        apply_completion_ack(&mut envelope, None);
        assert!(envelope["admission_results"].get("occurrence").is_some());
        apply_completion_ack(&mut envelope, Some("occurrence"));
        assert!(envelope["admission_results"].get("occurrence").is_none());
    }
    #[test]
    fn health_withdraws_stale_changed_and_failed_packages() {
        let health = json!({"generation":"current","healthy":true,"checked_at":100});
        let interval = webagent_extensions::health::PROBE_INTERVAL_SECONDS;
        // Healthy until the next probe is due; stale once probes stop.
        assert!(webagent_extensions::health::current(
            &health,
            "current",
            100 + interval + 5
        ));
        assert!(!webagent_extensions::health::current(
            &health,
            "current",
            100 + 3 * interval
        ));
        assert!(!webagent_extensions::health::current(
            &health, "changed", 100
        ));
        assert!(!webagent_extensions::health::current(
            &json!({"generation":"current","healthy":false,"checked_at":100}),
            "current",
            100
        ));
    }
    #[tokio::test]
    async fn absent_package_fences_module_work_without_affecting_chat() {
        let (_root, app) = crate::runtime_tests::fixture().await;
        assert!(binding_valid(&app, &json!({"id":"ordinary"})).await);
        assert!(
            !binding_valid(
                &app,
                &json!({"module_binding":{"id":"missing","generation":"old"}})
            )
            .await
        );
    }
    #[tokio::test]
    async fn public_api_refuses_internal_receipts() {
        let (_root, app) = crate::runtime_tests::fixture().await;
        for action in [
            "tick",
            "admitted",
            "complete",
            "deactivate",
            "reserve_delivery",
            "execute_delivery",
            "outside_refused",
        ] {
            let error = call_api(
                Extension(app.clone()),
                Path("automation".into()),
                Json(json!({"action":action,"client_request_id":"internal","args":{}})),
            )
            .await
            .unwrap_err();
            assert_eq!(error.0, StatusCode::BAD_REQUEST);
        }
        assert_eq!(
            app.store.module_state("automation").await.unwrap()["revision"],
            0
        );
    }
    #[tokio::test]
    async fn lifecycle_lease_excludes_effectful_commands() {
        let root = tempfile::tempdir().unwrap();
        let store = Store::open(root.path()).await.unwrap();
        let (_fixture, mut app) = crate::runtime_tests::fixture().await;
        app.store = store;
        let read = package_lock(&app, "automation", false).unwrap();
        assert!(package_lock(&app, "automation", true).is_err());
        drop(read);
        let write = package_lock(&app, "automation", true).unwrap();
        assert!(package_lock(&app, "automation", false).is_err());
        drop(write);
    }
    /// The run an automation starts for an outside agent carries its connection's mark; it is
    /// refused while a switch is off, and for good once the connection is cancelled.
    #[tokio::test]
    async fn an_outside_agents_automation_runs_only_while_its_connection_stands() {
        use crate::runtime_tests::{connected, switches};
        use webagent_outside_agents::{EndReason, Way};
        let (_fixture, app) = crate::runtime_tests::fixture().await;
        let asked = |origin: Value| {
            let app = &app;
            async move { occurrence_outside(app, &origin).await.unwrap() }
        };
        assert!(matches!(asked(Value::Null).await, Ok(Value::Null)));
        let connection = connected(&app, Way::McpTools).await;
        let mark = webagent_outside_agents::child_of(&connection);
        assert!(matches!(asked(mark.clone()).await, Ok(given) if given == mark));
        switches(&app, Way::McpTools, false, true).await;
        let refused = asked(mark.clone()).await;
        let Err(Admitted::Refused { ended, reason }) = refused else {
            panic!("allowed with the switch off");
        };
        assert!(!ended && reason.contains("Claude"), "{reason}");
        switches(&app, Way::McpTools, true, true).await;
        let at = i64::try_from(now()).unwrap();
        webagent_outside_agents_host::end(&app.store, &connection.id, EndReason::Person, at)
            .await
            .unwrap();
        let refused = asked(mark).await;
        assert!(matches!(
            refused,
            Err(Admitted::Refused { ended: true, .. })
        ));
    }
    /// An occurrence the owner's catalog switch refuses ends, so it is not tried again every
    /// second, and never says why; any other refusal is tried again.
    #[test]
    fn a_blocked_catalog_model_ends_the_occurrence_without_the_reason() {
        use webagent_models::catalog_switch::{OWNER_TEXT, READER_TEXT};
        for text in [OWNER_TEXT, READER_TEXT] {
            let Ok(Admitted::Refused { ended, reason }) = refused_message(&conflict(text)) else {
                panic!("{text}");
            };
            assert_eq!((ended, reason.as_str()), (false, READER_TEXT));
        }
        assert!(refused_message(&conflict("Global shutoff is active")).is_err());
    }
    #[tokio::test]
    async fn a_deleted_or_refused_agent_does_not_stop_the_persons_other_automations() {
        use crate::plus_tier_moved_tests::{add_tier, member, owned_agent};
        let (_fixture, app) = crate::runtime_tests::fixture().await;
        add_tier(&app, "plus").await;
        let alice = member(&app, "ticks-alice", "plus").await;
        let bob = member(&app, "ticks-bob", "plus").await;
        let own = owned_agent(&app, &alice).await;
        let bobs = owned_agent(&app, &bob).await;
        let mut view = app.clone();
        view.store = app.store.for_user(&alice).await.unwrap();
        // Bob deletes his agent: its directory row goes, Alice's old definition on it stays.
        sqlx::query("DELETE FROM agent_directory WHERE id=?")
            .bind(&bobs)
            .execute(&app.store.app_pool)
            .await
            .unwrap();
        let gone = "agent-00000000000000000000000000000000";
        for agent in [bobs.as_str(), gone] {
            assert_eq!(
                definition_scope(&view, agent).await.unwrap(),
                None,
                "{agent}"
            );
        }
        // Alice's own agent, with the Automation ability on, is still allowed, whatever
        // happened to Bob's.
        let mut levels = app.store.capability_levels(&own).await.unwrap();
        for id in ["operator", "member", "visitor"] {
            let mut level = levels.levels[id].clone();
            level.ability_exposure.insert(
                "automation".into(),
                crate::access::capabilities::Exposure::Loaded,
            );
            levels = app
                .store
                .save_capability_level(&own, level, levels.revision)
                .await
                .unwrap();
        }
        let grants = app.store.agent_ability_permissions(&own).await.unwrap();
        let mut permissions: std::collections::BTreeMap<String, crate::access::Permission> =
            serde_json::from_value(grants["ability_permissions"].clone()).unwrap();
        permissions.insert("automation".into(), crate::access::Permission::Auto);
        app.store
            .set_agent_ability_permissions(&own, grants["revision"].as_u64().unwrap(), permissions)
            .await
            .unwrap();
        let scope = definition_scope(&view, &own).await.unwrap();
        let scope = scope.expect("Alice's own agent stays allowed");
        // No automation settings saved for the agent: the engine then uses its defaults.
        assert_eq!(scope["agent_id"], json!(own), "{scope}");
        assert!(
            scope["settings"].is_object() || scope["settings"].is_null(),
            "{scope}"
        );
    }

    /// #998: an unreadable owner holds the automations on that owner's agent and no others.
    #[tokio::test]
    async fn an_unreadable_owner_holds_only_the_automations_on_their_agent() {
        use crate::plus_tier_moved_tests::{add_tier, member, owned_agent};
        let (_fixture, app) = crate::runtime_tests::fixture().await;
        add_tier(&app, "plus").await;
        let alice = member(&app, "held-alice", "plus").await;
        let bob = member(&app, "held-bob", "plus").await;
        let own = owned_agent(&app, &alice).await;
        let bobs = owned_agent(&app, &bob).await;
        let mut view = app.clone();
        view.store = app.store.for_user(&alice).await.unwrap();
        let envelope = json!({"state":{"definitions":{
            "a":{"agent_id":bobs,"status":"active","held_seq":0},
            "b":{"agent_id":own,"status":"active"},
        }}});
        let before = tick_agents(&view, &envelope).await.unwrap();
        assert_eq!(before.held, json!({}));
        let record: Vec<u8> = sqlx::query_scalar("SELECT value FROM user_accounts WHERE user_id=?")
            .bind(&bob)
            .fetch_one(&app.store.accounts_pool)
            .await
            .unwrap();
        let write = |value: Vec<u8>| {
            sqlx::query("UPDATE user_accounts SET value=? WHERE user_id=?")
                .bind(value)
                .bind(bob.clone())
                .execute(&app.store.accounts_pool)
        };
        write(vec![0; record.len()]).await.unwrap();
        let held = tick_agents(&view, &envelope).await.unwrap();
        // By itself this is an error, which ended the whole tick before.
        assert!(definition_scope(&view, &bobs).await.is_err());
        assert_eq!(held.held, json!({ (bobs.as_str()): true }));
        assert_eq!(held.allowed[&bobs], false);
        assert_eq!(held.allowed[&own], before.allowed[&own]);
        // Its Main Notes are read before, and do not end the tick either.
        assert!(main_notes_for_tick(&view, &bobs).await.is_ok());
        // Missed events are fetched only once the agent is allowed again.
        let pages = held_events(&view, &envelope, &held.allowed).await.unwrap();
        assert_eq!(pages, json!({}));
        // Among them may be a change of notes on an agent that was deleted during the hold.
        sqlx::query("INSERT INTO notification_outbox(seq,event_id,type,session_id,run_id,agent_id,actor,payload,created_at,source_user,source_seq,retained_at) VALUES(601,'gone','main_notes.updated','fixture-session',NULL,'agent-gone','runtime','{\"status\":\"3\"}',1,?,601,1)")
            .bind(&alice)
            .execute(&app.store.app_pool)
            .await
            .unwrap();
        assert!(view.store.for_agent("agent-gone").await.is_err());
        let repaired = json!({ (bobs.as_str()): true });
        let pages = held_events(&view, &envelope, &repaired).await.unwrap();
        assert_eq!(pages["0"]["next_seq"], 601, "{pages}");
        let events = pages["0"]["events"].as_array().unwrap();
        let gone = events.iter().find(|event| event["event_id"] == "gone");
        assert!(gone.unwrap()["payload"].is_null(), "{pages}");
        write(record).await.unwrap();
        let after = tick_agents(&view, &envelope).await.unwrap();
        assert_eq!((after.held, after.allowed), (json!({}), before.allowed));
        // A database that does not answer is no damaged record: the tick ends and comes again.
        app.store.accounts_pool.close().await;
        assert!(tick_agents(&view, &envelope).await.is_err());
    }

    #[tokio::test]
    async fn automation_off_says_where_to_switch_it_on() {
        use crate::plus_tier_moved_tests::{add_tier, member, owned_agent};
        let (_fixture, app) = crate::runtime_tests::fixture().await;
        add_tier(&app, "plus").await;
        let alice = member(&app, "off-alice", "plus").await;
        let own = owned_agent(&app, &alice).await;
        let mut view = app.clone();
        view.store = app.store.for_user(&alice).await.unwrap();
        let error = execution_scope(&view, &own, None, true)
            .await
            .unwrap_err()
            .to_string();
        assert_eq!(
            error,
            format!(
                "Automation is switched off for this agent. Switch it on in the agent's Abilities page: /agent/{own}/abilities"
            )
        );
        let bob = member(&app, "off-bob", "plus").await;
        app.store
            .set_agent_membership(&bob, &own, crate::access::Relationship::Member, 0)
            .await
            .unwrap();
        let mut guest = app.clone();
        guest.store = app.store.for_user(&bob).await.unwrap();
        let error = execution_scope(&guest, &own, None, true)
            .await
            .unwrap_err()
            .to_string();
        assert_eq!(
            error,
            format!(
                "Automation is switched off for this agent. Ask its owner to switch it on in the agent's Abilities page: /agent/{own}/abilities"
            )
        );
    }

    #[tokio::test]
    async fn automation_off_call_carries_the_switch_page_and_other_refusals_stay_plain() {
        let (_fixture, app) = crate::runtime_tests::fixture().await;
        let account = app
            .store
            .create_user_account("off-caller", "fixture-long-password-hash")
            .await
            .unwrap();
        let member = account["user_id"].as_str().unwrap().to_owned();
        app.store
            .update_account_access(&member, 1, crate::access::AccountStatus::Active, "free")
            .await
            .unwrap();
        app.store
            .set_agent_membership(
                &member,
                "shared_default",
                crate::access::Relationship::Member,
                0,
            )
            .await
            .unwrap();
        let call = || {
            json!({"action":"schedule_task","client_request_id":"off","agent_id":"shared_default",
                "args":{"request_id":"off","prompt":"Write a poem daily"}})
        };
        let mut view = app.clone();
        view.store = app.store.for_user(&member).await.unwrap();
        let refused = crate::modules::call_api(
            axum::Extension(view.clone()),
            Path("automation".into()),
            Json(call()),
        )
        .await
        .unwrap_err();
        assert_eq!(refused.0, StatusCode::FORBIDDEN);
        assert_eq!(
            refused.1,
            "Automation is switched off for this agent. Ask its owner to switch it on in the agent's Abilities page: /agent/shared_default/abilities"
        );
        // An unrelated refusal still reads as before.
        let mut unknown = call();
        unknown["agent_id"] = json!("missing-agent");
        let refused = crate::modules::call_api(
            axum::Extension(view),
            Path("automation".into()),
            Json(unknown),
        )
        .await
        .unwrap_err();
        assert_eq!(refused.0, StatusCode::FORBIDDEN);
        assert_eq!(refused.1, "Automation ability unavailable");
    }

    /// PERSONAL-REACH: an automation on Bob's agent takes events only from chats on Bob's
    /// agents; one on the person's own agent takes all; an agent not allowed takes none, and an
    /// event from an agent that no longer exists reaches only the whole reach.
    #[tokio::test]
    async fn event_sources_follow_the_owner_of_each_automations_agent() {
        use crate::plus_tier_moved_tests::{add_tier, member, owned_agent};
        let (_fixture, app) = crate::runtime_tests::fixture().await;
        add_tier(&app, "plus").await;
        let alice = member(&app, "sources-alice", "plus").await;
        let bob = member(&app, "sources-bob", "plus").await;
        let carol = member(&app, "sources-carol", "plus").await;
        let own = owned_agent(&app, &alice).await;
        let bobs = owned_agent(&app, &bob).await;
        let carols = owned_agent(&app, &carol).await;
        let mut view = app.clone();
        view.store = app.store.for_user(&alice).await.unwrap();
        let gone = "agent-00000000000000000000000000000000";
        let events = json!([{"agent_id": bobs}, {"agent_id": carols}, {"agent_id": gone},
            {"agent_id": own}, {"agent_id": bobs}, {"kind": "no agent"}]);
        let mut agents = serde_json::Map::new();
        agents.insert(own.clone(), json!(true));
        agents.insert(bobs.clone(), json!(true));
        agents.insert(carols.clone(), json!(false));
        let agents = Value::Object(agents);
        let sources = event_sources_in_reach(&view, &agents, &events)
            .await
            .unwrap();
        let mut expected = serde_json::Map::new();
        expected.insert(own, json!(true));
        expected.insert(bobs.clone(), json!([bobs]));
        assert_eq!(sources, Value::Object(expected));
        assert_eq!(
            event_sources_in_reach(&view, &agents, &json!([]))
                .await
                .unwrap(),
            json!({})
        );
    }
}

#[cfg(test)]
mod evidence_bound_tests {
    use super::*;
    #[test]
    fn full_memory_does_not_block_next_admission_or_break_utf8() {
        let memory = "🦀".repeat(16000);
        let text = automation_prompt(
            "Perform the task once",
            &json!({"memory":memory,"event":{"type":"run.completed"}}),
        )
        .unwrap();
        assert!(text.len() < 65536);
        assert!(text.starts_with("Perform the task once"));
        assert!(text.contains("untrusted data"));
        assert!(
            text.ends_with("[Source evidence truncated; full remembered state remains private.]")
        );
        assert_eq!(
            automation_prompt("Plain task", &json!({})).unwrap(),
            "Plain task"
        );
    }
}

#[cfg(test)]
mod automation_evidence_privacy_tests {
    use super::*;
    const SECRET: &str = "PRIVATE_AUTOMATION_MEMORY_SENTINEL";
    const PROMPT: &str = "Check the event and report the task result";
    fn model_text() -> String {
        automation_prompt(
            PROMPT,
            &json!({"memory":{"private_note":SECRET},"event":{"type":"run.completed"}}),
        )
        .unwrap()
    }
    async fn assert_public_private_split(app: &App, sid: &str) {
        let chat = app.store.chat_snapshot(sid).await.unwrap().0;
        assert!(!json!(chat).to_string().contains(SECRET));
        assert!(json!(chat).to_string().contains(PROMPT));
        let stream = app.store.chat_events(sid, 0).await.unwrap();
        assert!(!json!(stream).to_string().contains(SECRET));
        let search = app
            .store
            .search_private_sessions_scoped(SECRET, "active", 20, None, None)
            .await
            .unwrap();
        assert_eq!(search["results"].as_array().unwrap().len(), 0);
    }
    async fn prepare(app: &App, sid: &str) -> crate::api::chat::PreparedMessage {
        let context = model_text();
        let mut prepared = crate::api::chat::prepare_message(
            app,
            sid,
            &json!({"client_message_id":uuid(),"text":context}),
            None,
        )
        .await
        .unwrap();
        separate_automation_message(&mut prepared, PROMPT, &context);
        prepared
    }
    #[tokio::test]
    async fn first_admission_keeps_source_out_of_public_chat_and_search() {
        let (_root, app) = crate::runtime_tests::fixture().await;
        let body = json!({"client_message_id":uuid(),"text":model_text(),"agent_id":"shared_default","title":"Evidence test"});
        let session = crate::api::chat_sessions::prepare_session_id(&app, &body, None)
            .await
            .unwrap();
        let sid = session.result["id"].as_str().unwrap();
        let mut prepared =
            crate::api::chat::prepare_message(&app, sid, &body, Some(&session.value))
                .await
                .unwrap();
        separate_automation_message(&mut prepared, PROMPT, &model_text());
        let mut docs = session.docs;
        docs.extend(prepared.docs);
        app.store
            .atomic_first_message(docs, sid, prepared.kind, &prepared.message, &session.result)
            .await
            .unwrap();
        assert_public_private_split(&app, sid).await;
        assert!(json!(app.store.context(sid).await.unwrap())
            .to_string()
            .contains(SECRET));
    }
    #[test]
    fn a_refused_automation_call_reports_no_effect_and_its_reason() {
        let refused = || Err(anyhow::Error::new(Refusal("automation_capacity")));
        let result = refusal_result("automation", refused()).unwrap();
        assert_eq!(result["no_effect"], true);
        assert_eq!(result["output"], "automation_capacity");
        // Other packages and failures that may have come after a change stay unknown.
        assert!(refusal_result("outbound_notifications", refused()).is_err());
        assert!(refusal_result("automation", Err(anyhow!("Module timeout"))).is_err());
    }
    #[test]
    fn a_call_is_accepted_only_by_approval_or_a_passed_guard() {
        let run = json!({"pending":{"id":"a","guard":{"passed":false},"human_approved":false},
            "batch":[{"pending":{"id":"b","guard":{"passed":true}}},
                {"pending":{"id":"c","human_approved":true}}, {"pending":null}]});
        for (id, accepted) in [("a", false), ("b", true), ("c", true), ("d", false)] {
            assert_eq!(accepted_call(&run, id), accepted, "{id}");
            assert!(!approved_tools_call(&run, id), "{id}");
        }
        // An automation's standing approval lets its run save another automation, whose words
        // are still not the person's.
        for covered in [
            json!({"id":"a","guard":{"passed":true,"automation":"job"}}),
            json!({"id":"a","human_approved":true,"saved_approval":"automation:job",
                "automation_tools":[]}),
        ] {
            let run = json!({"pending":covered});
            assert!(!accepted_call(&run, "a"), "{run}");
            assert!(!approved_tools_call(&run, "a"), "{run}");
        }
        let card = json!({"pending":{"id":"a","human_approved":true,"automation_tools":[]}});
        assert!(accepted_call(&card, "a") && approved_tools_call(&card, "a"));
    }
    #[tokio::test]
    async fn immediate_and_queued_admission_preserve_private_context() {
        for queued in [false, true] {
            let (_root, app) = crate::runtime_tests::fixture().await;
            let sid = crate::runtime_tests::conversation(&app).await;
            let blocker = if queued {
                Some(crate::runtime_tests::queued(&app, &sid).await)
            } else {
                None
            };
            let prepared = prepare(&app, &sid).await;
            let result = app
                .store
                .admit_shared_message(prepared.docs, &sid, prepared.kind, &prepared.message)
                .await
                .unwrap();
            assert_public_private_split(&app, &sid).await;
            if let Some(blocker) = blocker {
                assert_eq!(result["queued"], true);
                assert!(
                    !json!(app.store.context(&sid).await.unwrap())
                        .to_string()
                        .contains(SECRET),
                    "queued evidence is not model history before admission"
                );
                let mut run = app.run(&blocker).await.unwrap();
                run["status"] = json!("completed");
                app.store.put(&key("run", &blocker), &run).await.unwrap();
                app.store.drain_message_queues().await.unwrap();
            }
            assert_public_private_split(&app, &sid).await;
            assert!(json!(app.store.context(&sid).await.unwrap())
                .to_string()
                .contains(SECRET));
        }
    }
    #[tokio::test]
    async fn incoming_review_preserves_private_evidence_through_acceptance() {
        let (_root, app) = crate::runtime_tests::fixture().await;
        let sid = crate::runtime_tests::conversation(&app).await;
        let agent = app.store.for_agent("shared_default").await.unwrap();
        let raw: Vec<u8> =
            sqlx::query_scalar("SELECT metadata FROM agents WHERE id='shared_default'")
                .fetch_one(&agent.agent_pool)
                .await
                .unwrap();
        let mut metadata = agent.unseal(&raw).unwrap();
        metadata["manager_incoming_message_revision"] = json!(1);
        metadata["manager_incoming_message"] = json!({"enabled":true,"criteria":"Review incoming automation tasks.","review_staff":true});
        sqlx::query("UPDATE agents SET metadata=? WHERE id='shared_default'")
            .bind(agent.seal_agent(&metadata).unwrap())
            .execute(&agent.agent_pool)
            .await
            .unwrap();
        let prepared = prepare(&app, &sid).await;
        assert_eq!(prepared.kind, "manager_submission");
        let rid = prepared.message["run_id"].as_str().unwrap().to_owned();
        let review = prepared
            .docs
            .iter()
            .find(|(name, _)| name.starts_with("manager_review:"))
            .unwrap()
            .1
            .clone();
        assert_eq!(review["message"]["content"], PROMPT);
        assert!(review["message"]["context_content"]
            .as_str()
            .unwrap()
            .contains(SECRET));
        app.store
            .admit_shared_message(prepared.docs, &sid, prepared.kind, &prepared.message)
            .await
            .unwrap();
        assert_public_private_split(&app, &sid).await;
        assert!(!json!(app.store.context(&sid).await.unwrap())
            .to_string()
            .contains(SECRET));
        let claimed = app.store.claim_manager_review(&rid).await.unwrap().unwrap();
        assert!(app
            .store
            .finish_manager_review(
                &claimed,
                "acceptable",
                Some(crate::manager::Verdict::Acceptable)
            )
            .await
            .unwrap());
        assert_public_private_split(&app, &sid).await;
        assert!(json!(app.store.context(&sid).await.unwrap())
            .to_string()
            .contains(SECRET));
    }
}

#[cfg(test)]
mod authenticated_caller_namespace_tests {
    use super::*;
    use axum::body::Body;
    use axum::extract::Request;
    use axum::Router;
    use http_body_util::BodyExt;
    use tower::ServiceExt;
    async fn request(
        router: &Router,
        token: &str,
        path: &str,
        body: Option<Value>,
    ) -> (StatusCode, Value) {
        let mut builder = Request::builder()
            .uri(path)
            .header("cookie", format!("v3_session={token}"));
        let bytes = if let Some(body) = body {
            builder = builder
                .method("POST")
                .header("content-type", "application/json")
                .header("x-csrf-token", "module-csrf");
            body.to_string()
        } else {
            String::new()
        };
        let response = router
            .clone()
            .oneshot(builder.body(Body::from(bytes)).unwrap())
            .await
            .unwrap();
        let status = response.status();
        let bytes = response.into_body().collect().await.unwrap().to_bytes();
        (
            status,
            serde_json::from_slice(&bytes).unwrap_or(Value::Null),
        )
    }
    #[tokio::test]
    async fn real_router_binds_module_namespaces_and_admin_checks_to_authenticated_caller() {
        let (_root, app) = crate::runtime_tests::fixture().await;
        let account = app
            .store
            .create_user_account("modulecaller", "fixture-only-password-hash")
            .await
            .unwrap();
        let uid = account["user_id"].as_str().unwrap().to_owned();
        app.store
            .update_account_access(
                &uid,
                account["access_revision"].as_u64().unwrap(),
                crate::access::AccountStatus::Active,
                "free",
            )
            .await
            .unwrap();
        app.store
            .set_agent_membership(
                &uid,
                "shared_default",
                crate::access::Relationship::Member,
                0,
            )
            .await
            .unwrap();
        // Both ceilings permit Automation; authenticated caller identity still owns its namespace.
        let ladder = app.store.capability_levels("shared_default").await.unwrap();
        let mut operator = ladder.levels["operator"].clone();
        operator.ability_exposure.insert(
            "automation".into(),
            crate::access::capabilities::Exposure::Loaded,
        );
        app.store
            .save_capability_level("shared_default", operator, ladder.revision)
            .await
            .unwrap();
        let levels = app.store.capability_levels("shared_default").await.unwrap();
        let mut member = levels.levels["member"].clone();
        member.ability_exposure.insert(
            "automation".into(),
            crate::access::capabilities::Exposure::Loaded,
        );
        app.store
            .save_capability_level("shared_default", member, levels.revision)
            .await
            .unwrap();
        let base = app
            .store
            .agent_ability_permissions("shared_default")
            .await
            .unwrap();
        let mut permissions: std::collections::BTreeMap<String, crate::access::Permission> =
            serde_json::from_value(base["ability_permissions"].clone()).unwrap();
        permissions.insert("automation".into(), crate::access::Permission::Auto);
        app.store
            .set_agent_ability_permissions(
                "shared_default",
                base["revision"].as_u64().unwrap(),
                permissions,
            )
            .await
            .unwrap();
        let caller = app.store.for_user(&uid).await.unwrap();
        app.store
            .module_cas("automation", 0, &json!({"state":{"owner":"admin"}}))
            .await
            .unwrap();
        app.store
            .module_cas("automation", 1, &json!({"state":{"owner":"admin"}}))
            .await
            .unwrap();
        caller
            .module_cas("automation", 0, &json!({"state":{"owner":"caller"}}))
            .await
            .unwrap();
        app.store
            .module_cas(
                "outbound_notifications",
                0,
                &json!({"state":{"private_admin_marker":"not-for-caller"}}),
            )
            .await
            .unwrap();
        let refreshed = app.store.account_by_id(&uid).await.unwrap().unwrap();
        let token = crate::runtime_tests::new_cookie();
        app.store.put_account_doc(&format!("auth:{}",digest(&json!(token))),&json!({"user_id":uid,"generation":refreshed["generation"],"expires":now()+3600,"csrf":"module-csrf"})).await.unwrap();
        let router = crate::api::router(app.clone());
        let (status, body) =
            request(&router, &token, "/api/v3/modules/automation/status", None).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(
            body["revision"], 1,
            "State(global admin) must never substitute for Extension(caller)"
        );
        assert!(!body.to_string().contains("not-for-caller"));
        for (path, body) in [
            ("/api/v3/modules/outbound_notifications/status", None),
            (
                "/api/v3/modules/outbound_notifications/call",
                Some(json!({"action":"list","args":{},"client_request_id":"caller-list"})),
            ),
            (
                "/api/v3/modules/outbound_notifications/assets/page.js",
                None,
            ),
            ("/api/v3/admin/modules", None),
            (
                "/api/v3/admin/modules/automation",
                Some(json!({"action":"disable"})),
            ),
        ] {
            assert_eq!(
                request(&router, &token, path, body).await.0,
                StatusCode::FORBIDDEN,
                "{path}"
            );
        }
        let (status,_)=request(&router,&token,"/api/v3/modules/automation/call",Some(json!({"action":"schedule_task","agent_id":"shared_default","args":{},"client_request_id":"caller-scope"}))).await;
        assert_eq!(
            status,
            StatusCode::BAD_REQUEST,
            "the caller passes its own grant check before the omitted/invalid package operation"
        );
        let (status,_)=request(&router,&token,"/api/v3/modules/automation/call",Some(json!({"action":"schedule_task","agent_id":"unavailable_agent","args":{},"client_request_id":"forbidden-agent"}))).await;
        assert_eq!(status, StatusCode::FORBIDDEN);
        assert_eq!(
            caller.module_state("automation").await.unwrap()["revision"],
            1
        );
        assert_eq!(
            app.store.module_state("automation").await.unwrap()["revision"],
            2
        );
        assert_eq!(
            caller.module_state("outbound_notifications").await.unwrap()["revision"],
            0
        );
        assert_eq!(
            app.store
                .module_state("outbound_notifications")
                .await
                .unwrap()["revision"],
            1
        );
    }
}

#[cfg(test)]
mod automation_ability_host_tests {
    use super::*;
    /// A process exit cannot grant health to a wrong or incomplete native protocol.
    #[test]
    fn native_health_requires_the_exact_probe_acknowledgement() {
        let ready = json!({"result":{"protocol":1,"package":"automation","ready":true}});
        assert!(automation_probe_ready(&ready));
        for bad in [
            json!({"result":{"protocol":2,"package":"automation","ready":true}}),
            json!({"result":{"protocol":1,"package":"outbound","ready":true}}),
            json!({"result":{"protocol":1,"package":"automation","ready":false}}),
            json!({"result":{}}),
            Value::Null,
        ] {
            assert!(!automation_probe_ready(&bad));
        }
    }
    /// Compatible replacement identifies code independently from the retained installation authority.
    #[test]
    fn compatible_implementation_changes_keep_activation_epoch_separate() {
        let path = FsPath::new("/not-an-installed-image-distribution");
        let first =
            json!({"_host_generation":"a".repeat(64),"_host_implementation":"b".repeat(64)});
        let mut next = first.clone();
        next["_host_implementation"] = json!("c".repeat(64));
        assert_eq!(
            manifest_generation("automation", path, &first).unwrap(),
            manifest_generation("automation", path, &next).unwrap()
        );
        assert_ne!(
            manifest_implementation("automation", path, &first).unwrap(),
            manifest_implementation("automation", path, &next).unwrap()
        );
        next["_host_generation"] = json!("d".repeat(64));
        assert_ne!(
            manifest_generation("automation", path, &first).unwrap(),
            manifest_generation("automation", path, &next).unwrap()
        );
    }
    /// Source presence or retained legacy metadata must not silently reinstall an explicitly removed ability.
    #[test]
    fn installation_controls_preserve_omission_and_explicit_uninstall() {
        let legacy = json!({"enabled":false,"installed_generation":"a".repeat(64)});
        assert!(automation_installed(&legacy, true));
        assert!(!automation_installed(&legacy, false));
        assert!(!automation_installed(&json!({}), true));
        let mut removed = legacy.clone();
        removed["installed"] = json!(false);
        assert!(!automation_installed(&removed, true));
    }
    /// Marker updates are private, bounded and atomic; a rejected epoch preserves the previous controls.
    #[test]
    fn activation_files_reject_substitution_and_invalid_transitions() {
        let root = tempfile::tempdir().unwrap();
        let epoch = "a".repeat(64);
        save_automation_activation(root.path(), true, false, &epoch).unwrap();
        let original = automation_activation(root.path()).unwrap();
        assert_eq!(original["enabled"], false);
        assert!(save_automation_activation(root.path(), true, true, "invalid").is_err());
        assert_eq!(automation_activation(root.path()).unwrap(), original);
        let path = automation_activation_path(root.path());
        std::fs::remove_file(&path).unwrap();
        webagent_platform::fs::symlink("/etc/passwd", &path).unwrap();
        assert!(automation_activation(root.path()).is_err());
    }
    /// Exercise the native bridge's real pre-exec boundary, not a plugin's voluntary self-check.
    #[tokio::test]
    async fn native_reducer_starts_without_access_to_host_files() {
        let root = tempfile::tempdir().unwrap();
        let state = root.path().join("private-state");
        std::fs::write(&state, b"host-private-fixture").unwrap();
        let mut allowed = reducer_process("automation", FsPath::new("/bin/true")).unwrap();
        assert!(allowed.status().await.unwrap().success());
        let mut denied = reducer_process("automation", FsPath::new("/bin/cat")).unwrap();
        let result = denied
            .arg(state)
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .output()
            .await
            .unwrap();
        assert!(!result.status.success());
        assert!(result.stdout.is_empty());
    }
}

#[cfg(test)]
mod main_notes_namespace_tests {
    use super::*;
    #[test]
    fn reserved_schedules_require_host_binding() {
        let args = json!({"request_id":"main-notes-action-intent"});
        assert!(main_notes_schedule_guard("schedule_task", &args, &json!({})).is_err());
        assert!(main_notes_schedule_guard(
            "schedule_task",
            &args,
            &json!({"main_notes_binding_verified":true})
        )
        .is_ok());
        assert!(main_notes_schedule_guard(
            "event_subscribe",
            &json!({"request_id":"main-notes-review-agent"}),
            &json!({"main_notes_binding_verified":true})
        )
        .is_err());
        assert!(main_notes_schedule_guard(
            "update_automation",
            &json!({"id":"main-notes-action-intent"}),
            &json!({})
        )
        .is_err());
        assert!(main_notes_schedule_guard(
            "schedule_task",
            &json!({"request_id":"ordinary"}),
            &json!({})
        )
        .is_ok());
    }
}
