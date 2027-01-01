// Shared application state and cross-boundary helpers used by API and loop.
// The default agent model and the model methods of `App` live in `webagent-app-models` (M1).
pub(crate) use webagent_app_models::{ModelSessionAuthority, DEFAULT_AGENT_MODEL};

// The application state is `webagent_app_state::App` (root split T3.0); its methods that
// need root code are `AppExt` below.
use crate::agent_storage::AgentStorageStoreExt;
use crate::store::shared_chat::SharedSessionStoreExt;
use crate::store::StoreRootExt;
use webagent_app_state::App;
use webagent_configuration::digest;
use webagent_host_core::key;
pub(crate) use webagent_host_core::{bad, conflict, now, uuid, Api, ApiError};
// The public run projection is pure and lives in its own small crate (root split run presentation).
use webagent_run_presentation::{public_context_summary, public_run, public_run_with_cost};
use webagent_usage::catalog_calls::Recorder;
// Shared handler helpers live below the root (root split T3.3).
use webagent_app_chat_access::session_agent_id;
use webagent_app_state::{
    default_session_abilities, default_session_mode, required, status, terminal,
};

async fn public_runs(app: &App, views: Vec<Value>) -> Result<Vec<Value>> {
    let mut result = Vec::with_capacity(views.len());
    // Whose run each row is, from a view that carries its requester (written in
    // the run's own transaction); `None` makes the projection read the full run, as for a
    // view written before the field existed and for the rows read through the full run below.
    let mut parties = Vec::with_capacity(views.len());
    for view in views {
        // Paused views need the owning record's private component marker; old
        // views need its model fields; runs under review need their parallel calls,
        // which views omit. Read through Store and project only safe fields.
        if view["status"] == "paused" || view["status"] == "recovery" || view["model"].is_null() {
            let run = app
                .run(
                    view["id"]
                        .as_str()
                        .ok_or_else(|| anyhow!("Run id missing"))?,
                )
                .await?;
            result.push(public_run_with_cost(&run));
            parties.push(None);
        } else {
            parties.push(
                view.get("requester_user_id")
                    .map(|_| shared_projection::party(app, &view)),
            );
            result.push(public_run_with_cost(&view));
        }
    }
    // Row i's people are entry i: both vectors grow in the same loop pass.
    debug_assert_eq!(result.len(), parties.len());
    // Leaves only the costs this reader may see (`Held::strip_run`).
    shared_projection::runs_with(app, &mut result, &parties).await?;
    Ok(result)
}

// Explicit allowlists prevent arbitrary persisted fields becoming diagnostic text.
fn public_assembly_attempt(event: &Value) -> Value {
    let Some(attempt) = event["attempt_id"]
        .as_str()
        .filter(|s| uuid::Uuid::parse_str(s).is_ok())
    else {
        return Value::Null;
    };
    let source = &event["report"];
    let mut report = serde_json::Map::new();
    for field in [
        "max_bytes",
        "instructions_json_bytes",
        "base_content_bytes",
        "guidance_content_bytes",
        "schemas_json_bytes",
        "history_json_bytes",
        "framing_bytes",
        "history_budget_bytes",
        "summary_reserve_bytes",
        "trigger_tokens_estimated",
        "tail_tokens_estimated",
        "characters_per_token",
    ] {
        if let Some(n) = source[field].as_u64() {
            report.insert(field.into(), json!(n));
        }
    }
    let outcome = match source["outcome"].as_str() {
        Some("ready") => "ready",
        Some("compaction_required") => "compaction_required",
        Some("failed") => "failed",
        _ => "unknown",
    };
    let code = source["failure_code"]
        .as_str()
        .filter(|c| {
            matches!(
                *c,
                "invalid_contribution"
                    | "overhead_exceeds_budget"
                    | "summary_reserve_unavailable"
                    | "envelope_exceeds_budget"
                    | "invalid_measurements"
                    | "no_safe_boundary"
                    | "stale_plan"
                    | "summary_length"
                    | "summary_did_not_shrink"
                    | "summary_missing"
                    | "summary_source_limit"
                    | "system_summary_input_unavailable"
                    | "manual_no_safe_boundary"
                    | "assembly_internal"
            )
        })
        .unwrap_or_default();
    let stage = source["stage"]
        .as_str()
        .filter(|s| {
            matches!(
                *s,
                "assembly"
                    | "selection"
                    | "instructions"
                    | "budget"
                    | "compaction_plan"
                    | "summary_input"
                    | "summary_validation"
            )
        })
        .unwrap_or("unknown");
    report.insert("outcome".into(), json!(outcome));
    report.insert("failure_code".into(), json!(code));
    report.insert("stage".into(), json!(stage));
    let mut compaction = serde_json::Map::new();
    for field in [
        "candidate_boundaries",
        "pending_calls",
        "duplicate_calls",
        "unmatched_calls_or_results",
        "source_limit_rejections",
        "tail_byte_rejections",
        "tail_character_rejections",
    ] {
        if let Some(n) = source["compaction"][field].as_u64() {
            compaction.insert(field.into(), json!(n));
        }
    }
    report.insert("compaction".into(), Value::Object(compaction));
    json!({"attempt_id":attempt,"report":report})
}
fn run_diagnostics(run: &Value) -> Value {
    const CHECKPOINTS: [&str; 8] = [
        "admission",
        "attachment_preparation",
        "context_assembly",
        "model_dispatch",
        "model_output",
        "pre_tool",
        "tool_result",
        "publication",
    ];
    let checkpoints = CHECKPOINTS
        .iter()
        .filter_map(|name| {
            let receipt = run.pointer(&format!("/workflow/receipts/{name}"))?;
            let decision = receipt["result"]["decision"].as_str()?;
            if !matches!(decision, "pass" | "reject") {
                return None;
            }
            let reason_code = if decision == "reject" {
                match receipt["result"]["reason"].as_str() {
                    Some("Publication exceeds configured limit") => "publication_limit",
                    Some("Tool invocation denied")
                    | Some("Tool invocation denied by policy or invalid arguments") => {
                        "tool_denied"
                    }
                    _ => "rejected",
                }
            } else {
                ""
            };
            Some(
                json!({"checkpoint":name,"decision":decision,"reason_code":reason_code,
            "policy_revision":receipt["policy_revision"],"turn":receipt["turn"],
            "call_index":receipt["call_index"]}),
            )
        })
        .collect::<Vec<_>>();
    json!({"run_id":run["id"],"session_id":run["session_id"],"status":run["status"],
        "uncertain":run["uncertain"],"checkpoints":checkpoints,
        "tool_failure":tools::failure::project(&run["latest_tool_failure"]),
        "repeat_guard":webagent_engine::tools::retry_guard::diagnostics(run),
        "context_summary":public_context_summary(run),
        "latest_context_assembly":public_assembly_attempt(&run["latest_context_assembly"]),
        "last_successful_assembly":public_context_summary(run),
        "ability_context":abilities::public_context(&run["ability_context"])})
}
async fn run_diagnostics_api(
    State(app): State<App>,
    Path((sid, rid)): Path<(String, String)>,
) -> Api {
    let _guard = app.gate.lock().await;
    if app.store.get(&key("session", &sid)).await?.is_none() {
        return Err(ApiError(StatusCode::NOT_FOUND, "Session not found".into()));
    }
    let run = app
        .run_fields(&rid)
        .await
        .map_err(|_| ApiError(StatusCode::NOT_FOUND, "Run not found".into()))?;
    if run["session_id"] != sid || !shared_chat::sees_run(&app, &rid).await? {
        return Err(ApiError(StatusCode::NOT_FOUND, "Run not found".into()));
    }
    let mut diagnostic = run_diagnostics(&run);
    if !shared_chat::held(&app)
        .await?
        .allows(webagent_chat::controls::Action::Context)
    {
        for field in [
            "context_summary",
            "latest_context_assembly",
            "last_successful_assembly",
        ] {
            diagnostic[field] = Value::Null;
        }
    }
    // A total of the whole chat, not of this run.
    diagnostic["reasoning_cleanup_logical_bytes_removed"] = if shared_chat::sees_part(&app) {
        Value::Null
    } else {
        json!(app.store.reasoning_cleanup_total(&sid).await?)
    };
    Ok(Json(diagnostic))
}
/// Grouped run-health issues of the session's conversation tree (the session, its spawn root
/// and the sub-agents under it): counts, kinds, tool names and message templates only.
async fn session_issues_api(State(app): State<App>, Path(sid): Path<String>) -> Api {
    if app.store.get(&key("session", &sid)).await?.is_none() {
        return Err(ApiError(StatusCode::NOT_FOUND, "Session not found".into()));
    }
    // Counts over the whole conversation tree: none for somebody who sees a part of the chat.
    if shared_chat::sees_part(&app) {
        let mut view = webagent_engine::runtime::health::aggregate(&[]);
        view["notes"] = json!([]);
        view["agent_issues"] = json!([]);
        return Ok(Json(view));
    }
    Ok(Json(app.store.issues(Some(&sid), 0).await?))
}
// Session access is checked again against the durable run before projecting
// progress. The projection contains no model, tool, or user message content.
async fn run_progress_api(State(app): State<App>, Path((sid, rid)): Path<(String, String)>) -> Api {
    let _guard = app.gate.lock().await;
    if app.store.get(&key("session", &sid)).await?.is_none() {
        return Err(ApiError(StatusCode::NOT_FOUND, "Session not found".into()));
    }
    let run = app
        .run_fields(&rid)
        .await
        .map_err(|_| ApiError(StatusCode::NOT_FOUND, "Run not found".into()))?;
    if run["session_id"] != sid || !shared_chat::sees_run(&app, &rid).await? {
        return Err(ApiError(StatusCode::NOT_FOUND, "Run not found".into()));
    }
    Ok(Json(task_progress::project(&run)))
}
async fn assembled_agent_instructions(store: &Store, agent_id: &str) -> Result<String> {
    context_assembly::pinned_instructions(
        provider::DEFAULT_INSTRUCTIONS,
        &store.instruction_slots(agent_id).await?,
    )
}
/// Advance a pinned cursor only for a typed, safe pre-response failure.
#[cfg(test)]
fn model_failure(run: &mut Value, error: &anyhow::Error) -> Result<()> {
    webagent_engine::runtime::failure::model_failure(run, error)
}
// Diagnostic ownership comes from the caller's Store, never model/run arguments.
// System requests use their own model ceiling, including instructions and JSON framing.
#[cfg(test)]
fn system_summary_input(
    context: &loop_runtime::Context,
    selection: &provider::ProviderSelection,
    prompt: String,
    max_bytes: usize,
) -> Result<Vec<Value>> {
    let input = vec![json!({"role":"user","content":prompt})];
    validate_system_summary_input(
        context,
        selection,
        &input,
        provider::DEFAULT_INSTRUCTIONS,
        max_bytes,
    )?;
    Ok(input)
}
#[cfg(test)]
/// Validate the complete summary envelope, including current instructions, against the System model and workflow byte ceilings.
fn validate_system_summary_input(
    context: &loop_runtime::Context,
    selection: &provider::ProviderSelection,
    input: &[Value],
    instructions: &str,
    max_bytes: usize,
) -> Result<()> {
    webagent_engine::runtime::failure::validate_system_summary_input(
        context,
        selection,
        input,
        instructions,
        max_bytes,
    )
}

#[cfg(test)]
mod system_budget_tests {
    use super::*;
    // Different role profiles must not let a large Standard budget authorize a smaller System request.
    #[test]
    fn compaction_uses_system_profile_and_counts_escaped_envelope() {
        let mut context = loop_runtime::Config::default().context;
        let standard = provider::ProviderSelection {
            provider: provider::ProviderId::OpenaiSubscription,
            model: "standard".into(),
        };
        let system = provider::ProviderSelection {
            provider: provider::ProviderId::OpenaiSubscription,
            model: "system".into(),
        };
        context.model_profiles.insert(
            "openai_subscription/system".into(),
            loop_runtime::ModelBudget {
                context_tokens: 512,
                output_reserve_tokens: 64,
                bytes_per_token: 1,
            },
        );
        let prompt = "\"\\\n".repeat(200);
        assert!(system_summary_input(&context, &standard, prompt.clone(), 262144).is_ok());
        assert!(system_summary_input(&context, &system, prompt, 262144).is_err());
        assert!(system_summary_input(&context, &standard, "small".into(), 8).is_err());
    }
}
fn live_tool_decision(
    app: &App,
    access: &access_policy::LiveAccess,
    name: &str,
    visibility: &Value,
    state: &Value,
    loaded: &Value,
) -> access::ToolDecision {
    app.engine()
        .live_tool_decision(access, name, visibility, state, loaded)
}
fn filter_ability_entry(
    app: &App,
    access: &access_policy::LiveAccess,
    entry: &mut Value,
    visibility: &Value,
    state: &Value,
    loaded: &Value,
) -> bool {
    app.engine()
        .filter_ability_entry(access, entry, visibility, state, loaded)
}
async fn agent_abilities(app: &App) -> Result<Value> {
    app.store.agent_abilities().await
}
async fn session_agent_abilities(app: &App, sid: &str) -> Result<Value> {
    app.engine().session_agent_abilities(sid).await
}
async fn session_ability_state(app: &App, sid: &str) -> Result<Value> {
    app.engine().session_ability_state(sid).await
}
async fn ability_controls(app: &App, sid: &str) -> Result<(u64, Value, Value)> {
    app.engine().ability_controls(sid).await
}
async fn session_mode(app: &App, sid: &str) -> Result<Value> {
    app.engine().session_mode(sid).await
}
fn marker(app: &App, shutoff: bool) -> Result<()> {
    let lock = File::open(app.control_dir.join("dispatch.lock"))?;
    lock.lock()?;
    let result = (|| {
        let mut f = OpenOptions::new()
            .write(true)
            .truncate(true)
            .open(app.control_dir.join("shutoff"))?;
        f.write_all(if shutoff { b"1" } else { b"0" })?;
        f.sync_all()?;
        Ok(())
    })();
    lock.unlock()?;
    result
}
/// Shared API/loop coordination folder (`/runtime/control`); never part of state.
fn control_root() -> PathBuf {
    std::env::var_os("V3_CONTROL_ROOT").map_or_else(
        || webagent_configuration::paths::runtime().join("control"),
        PathBuf::from,
    )
}
/// Restore persisted global control after launcher initialization, including API-only replacement.
/// Never infer enablement from container health: a saved shutoff remains disabled.
async fn restore_worker_control(app: &App) -> Result<()> {
    marker(app, app.shutoff().await?)
}
/// `App` methods that need root code (shared chat operations). The ones that need none are
/// inherent on `webagent_app_state::App`; the model methods are `webagent_app_models::ModelsAppExt`.
pub(crate) trait AppExt {
    /// Deletion is durable across API/loop processes. The epoch also catches a
    /// archive/restore occurring between polls; old work can never resume.
    async fn session_operation<T>(
        &self,
        sid: &str,
        cancel: CancellationToken,
        operation: impl std::future::Future<Output = Result<T>>,
    ) -> Result<T>;
}
impl AppExt for App {
    /// Deletion is durable across API/loop processes. The epoch also catches a
    /// archive/restore occurring between polls; old work can never resume.
    async fn session_operation<T>(
        &self,
        sid: &str,
        cancel: CancellationToken,
        operation: impl std::future::Future<Output = Result<T>>,
    ) -> Result<T> {
        crate::shared_chat::guard_operation(&self.store, sid, cancel, operation).await
    }
}
// Exit fixed offline smoke before state initialization; otherwise initialize the selected role at the shared v3 root.
// The release check for ability folders lives with the native catalog (below the root).
pub(crate) use webagent_native_catalog::abilities::ability_problems;

pub(crate) async fn run_process() -> Result<()> {
    // Before any database opens: every account's database needs several open files.
    let open_files = webagent_platform::process::raise_open_file_limit();
    if std::env::args().any(|argument| argument == "--boot-plan") {
        #[cfg(feature = "linked-context")]
        {
            // Stable host CLI calls the library directly, before state or credentials initialize.
            use std::io::Read;
            let mut bytes = Vec::new();
            std::io::stdin().take(65537).read_to_end(&mut bytes)?;
            if bytes.len() > 65536 {
                anyhow::bail!("Boot input bounds");
            }
            let input: webagent_boot_contracts::Request = serde_json::from_slice(&bytes)?;
            println!(
                "{}",
                serde_json::to_string(&webagent_boot_supervisor::plan(&input)?)?
            );
            return Ok(());
        }
        #[cfg(feature = "live-context")]
        anyhow::bail!("Linked boot planner unavailable in live core");
    }
    if std::env::args().nth(1).as_deref() == Some("--voice-service") {
        // The voice service (dictation or speech), started by the API as a child process.
        let arg = |n| std::env::args().nth(n).unwrap_or_default();
        return webagent_media::voice_service(&arg(2), &arg(3)).map_err(anyhow::Error::msg);
    }
    if std::env::args().nth(1).as_deref() == Some("--inference-service") {
        // The local inference service (embeddings), started by the API as a child process.
        return webagent_inference::serve();
    }
    if std::env::args().nth(1).as_deref() == Some("--recover-admin") {
        // Host recovery for a locked-out administrator (run by the user, never a route).
        return crate::accounts::recover_admin().await;
    }
    if std::env::args().nth(1).as_deref() == Some("--accounts-back") {
        // Host step before an older version starts (docs/account-databases.md, "Going back").
        let state = webagent_configuration::paths::state();
        match webagent_accounts_host::place::run_copy_back(&state).await? {
            Some(rows) => println!("The accounts are back in app.db; rows copied: {rows}"),
            None => println!("The accounts are in app.db already; nothing to do"),
        }
        return Ok(());
    }
    if std::env::args().nth(1).as_deref() == Some("--end-all-sign-ins") {
        // Host step after a backup was put back (docs/account-databases.md, "Copies").
        let state = webagent_configuration::paths::state();
        let ended = webagent_accounts_host::place::end_all_sign_ins(&state).await?;
        println!(
            "Every sign-in ended; records ended: {ended}. Still to do by hand: outside agents \
             (docs/restore-development.md), webhooks and paired bridge computers \
             (docs/account-databases.md, \"Copies\")"
        );
        return Ok(());
    }
    if std::env::args().nth(1).as_deref() == Some("--accounts-check") {
        // What would stop the move of the accounts, counted on a backup.
        let state = webagent_configuration::paths::state();
        println!(
            "{}",
            webagent_accounts_host::place::run_check(&state).await?
        );
        return Ok(());
    }
    if std::env::args().nth(1).as_deref() == Some("--config-match-eval") {
        // Score the matcher against request sets (crates/modules/inference/eval/*-set.jsonl).
        return webagent_inference::evaluate(&std::env::args().skip(2).collect::<Vec<_>>());
    }
    if std::env::args().nth(1).as_deref() == Some("--tool-match-eval") {
        // Score tool and list_skills ranking (crates/modules/inference/eval/tool-match-eval.jsonl).
        return crate::tool_match_eval::evaluate(&std::env::args().skip(2).collect::<Vec<_>>());
    }
    if std::env::args().nth(1).as_deref() == Some("--find-eval") {
        // Score file_search find ranking (crates/modules/administration/eval/find-eval.jsonl).
        #[cfg(all(feature = "local-worker", feature = "administrator"))]
        return crate::find_eval::evaluate(&std::env::args().skip(2).collect::<Vec<_>>());
        #[cfg(not(all(feature = "local-worker", feature = "administrator")))]
        anyhow::bail!("This build has no local tool worker");
    }
    if std::env::args().nth(1).as_deref() == Some("--tool-worker") {
        // The tool worker, started by the container launcher under the worker identity.
        #[cfg(feature = "local-worker")]
        return Ok(webagent_worker::serve(webagent_worker::Config::from_env()?).await?);
        #[cfg(not(feature = "local-worker"))]
        anyhow::bail!("This build has no local tool worker");
    }
    if std::env::args().any(|argument| argument == "--context-smoke") {
        println!("{}", crate::engine_components::context_smoke().await?);
        return Ok(());
    }
    // Levels per log target from config/system/logging.json (docs/logging.md).
    let (log_filter, log_problem) = crate::logging::filter()?;
    // Error and warning lines are also counted into detected issues (docs/issue-reporting.md,
    // "System failures").
    {
        use tracing_subscriber::layer::SubscriberExt;
        use tracing_subscriber::util::SubscriberInitExt;
        tracing_subscriber::registry()
            .with(log_filter)
            .with(tracing_subscriber::fmt::layer())
            .with(webagent_issue_reporting::system::LogCounter)
            .init();
    }
    if let Some(problem) = log_problem {
        tracing::error!("{problem}");
    }
    if let Some(path) = std::env::args()
        .skip(1)
        .find_map(|arg| arg.strip_prefix("--validate-assets=").map(PathBuf::from))
    {
        // Tool schemas come from the candidate's own tool folders.
        webagent_abilities::tool_definitions::use_root(path.join("abilities"));
        let catalog = abilities::Catalog::load_snapshot(&path.join("abilities"))?;
        // With `--validate-baseline=<live root>` (an asset-only release ships no Rust code)
        // tool schemas also keep what their code receives.
        let baseline = std::env::args()
            .skip(1)
            .find_map(|arg| arg.strip_prefix("--validate-baseline=").map(PathBuf::from));
        let problems = ability_problems(&path.join("abilities"), baseline.as_deref());
        anyhow::ensure!(
            problems.is_empty(),
            "Abilities cannot be released: {}",
            problems.join("; ")
        );
        let engine = crate::engine_components::load(&path, "candidate")?;
        let prompts: Value =
            serde_json::from_slice(&crate::live_assets::prompt_defaults_at(Some(&path))?)?;
        crate::api::live_configuration::validate_source_prompts(&prompts)?;
        for id in [
            "app_ui",
            "chat",
            "context_compaction",
            "tool_output_retention",
            "access_policy",
            "message_visibility",
            "closing_status",
            "shared_chats",
        ] {
            let file = if id == "access_policy" {
                webagent_access::policy_file::LIVE_POLICY.to_owned()
            } else {
                crate::api::live_configuration::live(id)
                    .map(str::to_owned)
                    .ok_or_else(|| anyhow!("Unknown live configuration"))?
            };
            let bytes = std::fs::read(path.join(file))?;
            if id == "tool_output_retention" {
                crate::tool_output::Policy::parse(&bytes)
                    .map_err(|_| anyhow!("Candidate retention validation failed"))?;
            }
            let value: Value = serde_json::from_slice(&bytes)?;
            crate::api::live_configuration::validate(id, &value)?;
        }
        // The remaining live files, through their owners' readers; an absolute path reads
        // exactly the candidate's file.
        loop_runtime::Config::read(&path.join(webagent_engine::runtime::config::LIVE))?;
        webagent_diagnostics::config::Config::read(
            &path.join(webagent_diagnostics::config::Config::LIVE),
        )?;
        webagent_engine::components::validate_controls(
            &path.join(webagent_engine::components::LIVE),
        )?;
        webagent_engine::runtime::auto_plus::validate_file(&std::fs::read_to_string(
            path.join(webagent_engine::runtime::auto_plus::FILE),
        )?)?;
        webagent_manager::decision_settings::Settings::parse(&std::fs::read(
            path.join(webagent_manager::decision_settings::FILE),
        )?)?;
        let providers = webagent_models::providers::validate_folder(
            &path.join(webagent_models::providers::FOLDER),
        )?;
        // Composition is read-only: no model preparation, credential access or provider dispatch.
        let state_root = webagent_configuration::paths::state();
        let effective = provider::Provider::instructions_for_snapshot("", &state_root, Some(&path))
            .map_err(|_| anyhow!("Effective prompt validation failed"))?;
        // This reader uses mounted state/current fallback, independently of the candidate source above.
        // Validation containers have no checkout: validate the candidate's own live file.
        let mounted_retention = crate::tool_output::Policy::read_in(std::slice::from_ref(&path))
            .map_err(|_| anyhow!("Candidate retention validation failed"))?;
        println!(
            "{}",
            json!({"catalog_version":catalog.version(),"abilities":catalog.ids().len(),"engine_components":engine.entries.len(),"providers":providers,
            "effective_prompt_digest":digest(&json!(effective)),
            "mounted_retention_digest":digest(&json!(mounted_retention))})
        );
        return Ok(());
    }
    // Logged only for the services: `--validate-assets` prints its JSON result on stdout.
    tracing::info!(open_files = ?open_files, "Open-file limit");
    let root = webagent_configuration::paths::state();
    let role = std::env::var("V3_PROCESS_ROLE").unwrap_or_else(|_| "api".into());
    if role == "health" {
        let url = format!("sqlite://{}?mode=ro", root.join("db/app.db").display());
        let pool = sqlx::SqlitePool::connect(&url).await?;
        // Healthy when every loop 0..n has a serving member row younger than 10 s and all live
        // rows agree on n (the same rule as the API's readiness).
        let counts: Vec<(i64, i64)> = sqlx::query_as(
            "SELECT n,sum(serving) FROM loop_members
            WHERE updated_at BETWEEN unixepoch()-10 AND unixepoch() AND idx<n GROUP BY n",
        )
        .fetch_all(&pool)
        .await?;
        pool.close().await;
        return if matches!(counts.as_slice(), [(loops, live)] if loops == live) {
            Ok(())
        } else {
            Err(anyhow!("V3 loop heartbeat is stale"))
        };
    }
    // `desktop` runs the API and the loop in one process (installed apps, no containers).
    if !matches!(role.as_str(), "api" | "loop" | "desktop") {
        return Err(anyhow!("Invalid v3 process role"));
    }
    let desktop = role == "desktop";
    // With `scheduler.loops` above 1 the loop container's program only starts and watches that
    // many loop processes of itself (`webagent_engine::supervisor`); each child is told its
    // index. One loop runs in this process, as before.
    if role == "loop" && std::env::var_os("V3_LOOP_INDEX").is_none() {
        let loops = loop_runtime::Config::live()?.0.scheduler.loops;
        if loops > 1 {
            // Its loops no longer inherit the API token (taken out in `main`); an invalid one
            // is still refused here, before any loop starts.
            webagent_accounts::start_message_api_token_hash()?;
            return webagent_engine::supervisor::supervise(loops, &std::env::current_exe()?).await;
        }
    }
    // A loop process is loop `V3_LOOP_INDEX` of `V3_LOOPS` (one loop by default) and serves
    // only its share of the accounts; it must know that before it opens any (see
    // `webagent_engine::partition`). A desktop process is the one loop.
    let member = match role.as_str() {
        "loop" => Some(webagent_engine::partition::Member::from_environment()?),
        "desktop" => Some(webagent_engine::partition::Member::default()),
        _ => None,
    };
    if let Some(member) = member {
        webagent_engine::partition::join(member);
    }
    std::fs::create_dir_all(&root)?;
    // One process per loop index: the lock is runtime coordination, never kept in state.
    // The container launcher (`--launch`) creates the control files; a desktop process
    // has no launcher, so it creates any that are missing (dispatch starts switched on).
    if desktop {
        std::fs::create_dir_all(control_root())?;
        for (name, content) in [("dispatch.lock", ""), ("shutoff", "0")] {
            let path = control_root().join(name);
            if !path.exists() {
                std::fs::write(path, content)?;
            }
        }
    }
    let lock = if let Some(member) = member {
        std::fs::create_dir_all(control_root())?;
        let lock = OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .open(
                control_root().join(webagent_engine::partition::indexed_name(
                    "loop.lock",
                    member.index,
                )),
            )?;
        lock.try_lock()
            .map_err(|_| anyhow!("Another v3 loop owns this state"))?;
        Some(lock)
    } else {
        None
    };
    // Live configuration files are saved through the broker, before any owner reads them.
    // A desktop install has no broker: the app saves its own copy of the live files.
    if desktop {
        crate::live_files::install_direct();
    }
    crate::live_files::install(PathBuf::from(
        std::env::var("V3_BUILD_SOCKET").unwrap_or_else(|_| {
            webagent_configuration::paths::runtime()
                .join("build/build.sock")
                .to_string_lossy()
                .into_owned()
        }),
    ));
    // The agents are checked before anything opens one (#519).
    let store = Store::open_before_agents(&root).await?;
    // Each loop counts for itself: one that is ready does not make this version known to another.
    let part = member.map_or_else(|| role.clone(), |member| format!("{role}{}", member.index));
    let program = crate::agent_storage::start::program(&part).await?;
    // The release and the start of this program's digest, for billing's log.
    let digest = program.rsplit(':').next().unwrap_or_default();
    let version = format!("{}+{digest:.12}", env!("CARGO_PKG_VERSION"));
    let checking = std::time::Instant::now();
    let stopped_agents = crate::agent_storage::start::check(&store, &program).await?;
    tracing::info!(
        seconds = checking.elapsed().as_secs_f32(),
        "The agents' databases were checked"
    );
    for found in &stopped_agents {
        tracing::error!(agent = %found.agent, reason = %found.reason, "Agent stopped by the safety check");
    }
    store.open_agents().await?;
    // C6: the shared application database keeps a connection open; checkpoint it when idle.
    tokio::spawn(webagent_storage::pool::checkpoint_when_idle(
        store.app_pool.clone(),
        root.join("db/app.db-wal"),
    ));
    if store.accounts_place.cipher.is_some() {
        tokio::spawn(webagent_storage::pool::checkpoint_when_idle(
            store.accounts_pool.clone(),
            root.join(format!(
                "{}-wal",
                webagent_storage::pool::APP_ACCOUNTS_DATABASE
            )),
        ));
    }
    // Plugin packages follow the API's role in a desktop process.
    let service_role = if desktop { "api" } else { role.as_str() };
    diagnostics::init(&root, &store, service_role).await;
    optimization::init(&root, service_role).await;
    mcp::bridge::init(&root, service_role).await;
    store.migrate_agent_storage(&root).await?;
    // The built-in Designer agent; a failure leaves the Designer unavailable, never stops the start.
    crate::api::designer::start_designer_agent(&store).await;
    #[cfg(all(unix, feature = "administrator"))]
    crate::api::audit_watch::start_build_agents(&store).await;
    let (runtime, runtime_path) = loop_runtime::Config::live()?;
    // The API routes wake hints over the configured loops until readiness reads the live ones.
    if member.is_none() {
        webagent_engine::partition::set_routes(runtime.scheduler.loops);
    }
    // The live policy file, reread at call boundaries; fail start-up only if it is invalid.
    let compaction_config_path = context_compaction::Config::configured_path();
    context_compaction::Config::configured()?;
    crate::engine_components::initialize(&root)?;
    store.configure_cache(runtime.cache.context_budget_bytes);
    store
        .accounts_repository()
        .retire_bootstrap_credential()
        .await?;
    for (k, v) in [
        ("settings", json!({"model":DEFAULT_AGENT_MODEL})),
        ("control", json!({"shutoff":false})),
    ] {
        if store.get(k).await?.is_none() {
            store.put(k, &v).await?;
        }
    }
    store.backfill_shared_directory().await?;
    migrate_default_agent_model(&store).await?;
    migrate_provider_selection(&store).await?;
    crate::tools::install_tool_defaults();
    let abilities_root = std::env::var("V3_ABILITIES_ROOT").unwrap_or_else(|_| {
        webagent_configuration::paths::app()
            .join("abilities")
            .to_string_lossy()
            .into_owned()
    });
    let catalog = abilities::Catalog::load(&PathBuf::from(abilities_root))?;
    store.ensure_agent_connections(&catalog.ids()).await?;
    let bridge = Arc::new(harness_bridge::Queue(store.clone()));
    // Model catalog calls; billing reads them while it is on (docs/billing.md).
    let recorder = Recorder::start(
        &store.app_pool,
        webagent_access::billing_store::confirmed(&store.app_pool),
    );
    warn_retired_environment(|name| std::env::var_os(name).is_some());
    let step_parallelism = runtime.scheduler.step_parallelism;
    let app = App {
        runtime: Arc::new(RwLock::new(runtime)),
        runtime_path,
        compaction_config_path,
        message_api_token_hash: webagent_accounts::start_message_api_token_hash()?,
        store,
        chat_actor: None,
        chat_access: None,
        identity: None,
        abilities: Arc::new(catalog),
        gate: Arc::new(webagent_gate::Gate::with_step_parallelism(step_parallelism)),
        provider: provider::Provider::new()
            .with_bridge(bridge)
            .with_recorder(recorder),
        refresh: Arc::new(Mutex::new(())),
        login: Arc::new(RwLock::new(None)),
        active: Arc::new(Mutex::new(HashMap::new())),
        slots: Arc::new(Semaphore::new(Semaphore::MAX_PERMITS)),
        ready: Arc::new(AtomicBool::new(false)),
        stop: CancellationToken::new(),
        login_attempts: webagent_accounts::LoginAttempts::default(),
        control_dir: control_root(),
        tool_socket: PathBuf::from(std::env::var("V3_TOOL_SOCKET").unwrap_or_else(|_| {
            webagent_configuration::paths::runtime()
                .join("worker/tools.sock")
                .to_string_lossy()
                .into_owned()
        })),
        build_socket: PathBuf::from(std::env::var("V3_BUILD_SOCKET").unwrap_or_else(|_| {
            webagent_configuration::paths::runtime()
                .join("build/build.sock")
                .to_string_lossy()
                .into_owned()
        })),
        secure: std::env::var("V3_SECURE_COOKIE").unwrap_or_else(|_| "true".into()) != "false",
        // Checkout-relative: read live (`live-files.json`) on every use.
        chat_preferences_path: PathBuf::from(webagent_chat::configuration::LIVE_PREFERENCES),
    };
    // Each half stops on SIGTERM or Ctrl-C; a desktop process also when the app window
    // closes its standard input (`V3_STOP_ON_STDIN_EOF=1`).
    let stop = CancellationToken::new();
    if std::env::var_os("V3_STOP_ON_STDIN_EOF").is_some_and(|value| value == "1") {
        let stop = stop.clone();
        tokio::spawn(async move {
            use tokio::io::AsyncReadExt;
            let mut sink = Vec::new();
            let _ = tokio::io::stdin().read_to_end(&mut sink).await;
            stop.cancel();
        });
    }
    // Once ready, this program's next starts are ordinary restarts for the check of the agents.
    let started = app.clone();
    let is_loop = role == "loop";
    tokio::spawn(async move {
        while !started.ready.load(Ordering::Acquire) {
            tokio::time::sleep(Duration::from_millis(500)).await;
        }
        let store = &started.store;
        if let Err(error) = webagent_storage::agent_start::started(&store.app_pool, &program).await
        {
            tracing::warn!(%error, "This version's first start was not recorded");
        }
        if let Err(error) = crate::agents_api::report_stopped(store).await {
            tracing::warn!(%error, "A stopped agent was not filed as an issue");
        }
        // Every process logs it; the loops leave the tracker entry to the API.
        if let Err(error) =
            crate::api::live_configuration::report_lowered_limits(&store.root, !is_loop).await
        {
            tracing::warn!(%error, "The run limits were not checked against each other");
        }
    });
    match role.as_str() {
        "loop" => serve_loop(app, lock, stop).await,
        "api" => serve_api(app, true, stop, version).await,
        _ => {
            // The loop drains its runs after the API stops taking requests, then closes
            // the shared database pools.
            let worker = tokio::spawn(serve_loop(app.clone(), lock, stop.clone()));
            let api = serve_api(app, false, stop.clone(), version).await;
            stop.cancel();
            worker.await??;
            api
        }
    }
}

/// The agent loop: recovers and dispatches runs until stopped, then drains them.
async fn serve_loop(app: App, lock: Option<std::fs::File>, stop: CancellationToken) -> Result<()> {
    let progress = agent_loop::watchdog::Progress::new();
    let _watchdog = agent_loop::watchdog::Watchdog::start(progress.clone())?;
    restore_worker_control(&app).await?;
    let member = webagent_engine::partition::own().unwrap_or_default();
    let owner = uuid();
    let mut signal = webagent_platform::signal::terminate()?;
    // The member fence: serve nothing while a live loop of another index runs with a different
    // loop count (an old process during a count change), so no account is served twice.
    loop {
        progress.at(agent_loop::watchdog::Stage::Startup);
        let starting = webagent_engine::partition::MemberState::Starting;
        match app.store.beat_loop_member(member, &owner, starting).await {
            Ok(true) => break,
            Ok(false) => tracing::warn!(
                index = member.index,
                loops = member.loops,
                "A live loop runs with a different loop count; waiting"
            ),
            Err(error) => tracing::error!("Loop member fence unavailable: {error}"),
        }
        tokio::select! {
            _=signal.recv()=>return Ok(()),
            _=tokio::signal::ctrl_c()=>return Ok(()),
            _=stop.cancelled()=>return Ok(()),
            _=tokio::time::sleep(Duration::from_secs(2))=>{}
        }
    }
    webagent_engine::partition::set_member_owner(&owner);
    // MEMORY-BOUND M1b: this loop process's automatic release of kept free memory (off unless
    // the storage settings switch it on; one task per process).
    tokio::spawn(webagent_issue_reporting::system::system_task(
        api::release_memory_automatically(stop.clone()),
    ));
    webagent_issue_reporting::system::spawn(
        webagent_configuration::paths::state(),
        webagent_store_host::issue_consent::consent(app.store.clone()),
    );
    // SLOT-COUNTERS: this loop's slot counters reach the Capacity answer every 10 s.
    let counters = (app.store.clone(), owner.clone(), stop.clone());
    tokio::spawn(webagent_issue_reporting::system::system_task(async move {
        let (store, owner, stop) = counters;
        loop {
            if let Err(error) = store.record_loop_counters(member, &owner).await {
                tracing::warn!(%error, "Loop slot counters not recorded");
            }
            tokio::select! {
                _ = stop.cancelled() => break,
                _ = tokio::time::sleep(Duration::from_secs(10)) => {}
            }
        }
    }));
    // This loop's earlier process is gone: the run places it held go back (start-up recovery
    // queues its runs again).
    app.store.release_places_of_loop(member.index).await?;
    recover(&app, true).await?;
    app.ready.store(true, Ordering::Release);
    let slots = app.store.clone();
    let runtime_path = app.runtime_path.clone();
    tokio::spawn(async move {
        slots
            .prime_requester_slots(move || slot_reconcile_interval(&runtime_path))
            .await
    });
    // Load the local inference model and embed the skill catalog before the first message;
    // best effort, so a failure only slows the first list_skills. Loop 0 only: the model is
    // loaded once for the installation, not once per loop.
    let warm = app.clone();
    tokio::spawn(async move {
        if member.index != 0 {
            return;
        }
        let started = std::time::Instant::now();
        match crate::tools::core_skills::warm_inference(&warm).await {
            Some(items) => tracing::info!(
                items,
                seconds = started.elapsed().as_secs_f32(),
                "Local inference warmed"
            ),
            None => tracing::warn!("Local inference warm-up failed"),
        }
    });
    let mut scheduler = tokio::spawn(futures_util::FutureExt::boxed(scheduler_with_progress(
        app.clone(),
        progress.clone(),
    )));
    tokio::select! {
        _=signal.recv()=>{},
        _=tokio::signal::ctrl_c()=>{},
        _=stop.cancelled()=>{},
        result=&mut scheduler=>{
            // A dispatcher panic/early return must terminate the supervised
            // process rather than leave healthy lease renewers running alone.
            return Err(anyhow!("Loop dispatcher exited unexpectedly: {}", if result.is_err() {"task failure"} else {"early return"}));
        }
    }
    // Drain: clearing `ready` stops dispatch and pauses each run before its next
    // step, so a planned restart cuts off only calls that outlast the timeout.
    app.ready.store(false, Ordering::Release);
    // Mark this restart as planned for startup recovery, unless the broker already
    // recorded its deploy job there. The broker writes loop 0's mark; another loop copies it.
    let shared = app.control_dir.join("restart-cause.json");
    let cause = app
        .control_dir
        .join(webagent_engine::partition::indexed_name(
            "restart-cause.json",
            member.index,
        ));
    if !cause.exists() {
        let planned = std::fs::read(&shared)
            .ok()
            .filter(|_| member.index != 0)
            .unwrap_or_else(|| br#"{"planned":true}"#.to_vec());
        let _ = std::fs::write(&cause, planned);
    }
    let drain = Duration::from_secs(app.runtime.read().await.scheduler.drain_timeout_seconds);
    let started = tokio::time::Instant::now();
    let active = app.active.lock().await.len();
    crate::diagnostics::lifecycle(
        "Loop drain started",
        json!({"active_runs":active,"drain_timeout_seconds":drain.as_secs()}),
    );
    while !app.active.lock().await.is_empty() && started.elapsed() < drain {
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
    let remaining = app.active.lock().await.len();
    crate::diagnostics::lifecycle(
        "Loop drain ended",
        json!({"reason":if remaining == 0 {"all_paused"} else {"timeout"},
            "seconds":started.elapsed().as_secs(),"cut_off_runs":remaining}),
    );
    app.stop.cancel();
    for token in app.active.lock().await.values() {
        token.cancel();
    }
    // A stuck gate must not make SIGTERM wait forever.
    if tokio::time::timeout(Duration::from_secs(12), &mut scheduler)
        .await
        .is_err()
    {
        scheduler.abort();
    }
    let deadline = tokio::time::Instant::now() + Duration::from_secs(12);
    while !app.active.lock().await.is_empty() && tokio::time::Instant::now() < deadline {
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    let _ = marker(&app, true);
    app.stop.cancel();
    for token in app.active.lock().await.values() {
        token.cancel();
    }
    let _ = app.store.leave_loop_members(member, &owner).await;
    tokio::time::sleep(Duration::from_secs(1)).await;
    app.store.pool.close().await;
    app.store.agent_pool.close().await;
    app.provider.drain_records().await;
    app.store.app_pool.close().await;
    drop(lock);
    Ok(())
}

/// Admission-lock R5: the wait between periodic requester-slot reconcile passes, read live
/// from the runtime file (`scheduler.slot_reconcile_seconds`); an unreadable file keeps the
/// default.
fn slot_reconcile_interval(path: &std::path::Path) -> Duration {
    Duration::from_secs(loop_runtime::Config::read(path).map_or(
        webagent_engine::runtime::config::DEFAULT_SLOT_RECONCILE_SECONDS,
        |config| config.scheduler.slot_reconcile_seconds,
    ))
}

/// The HTTP API; `close_pools` is false when a loop in this process still needs them.
/// `version` names this program to the billing service.
async fn serve_api(
    app: App,
    close_pools: bool,
    stop: CancellationToken,
    #[cfg_attr(
        not(all(unix, feature = "server-bins")),
        expect(unused_variables, reason = "Only server builds connect to billing")
    )]
    version: String,
) -> Result<()> {
    restore_worker_control(&app).await?;
    app.ready.store(true, Ordering::Release);
    let listener = tokio::net::TcpListener::bind(
        std::env::var("V3_LISTEN").unwrap_or_else(|_| "0.0.0.0:8080".into()),
    )
    .await?;
    tracing::info!("WebAgent v3 API ready");
    webagent_accounts_host::place::look_before_move(
        app.store.app_pool.clone(),
        app.store.codec.clone(),
    );
    let slots = app.store.clone();
    let runtime_path = app.runtime_path.clone();
    tokio::spawn(async move {
        slots
            .prime_requester_slots(move || slot_reconcile_interval(&runtime_path))
            .await
    });
    let notification_relay = tokio::spawn(futures_util::FutureExt::boxed(
        api::notifications::service(app.clone()),
    ));
    #[cfg(feature = "administrator")]
    let administrator_watch = tokio::spawn(futures_util::FutureExt::boxed(
        webagent_issue_reporting::system::system_task(administrator_services::watch(app.clone())),
    ));
    tokio::spawn(webagent_issue_reporting::system::system_task(
        crate::phase3_api::sweep_browser_folders(app.clone()),
    ));
    tokio::spawn(webagent_issue_reporting::system::system_task(
        api::storage_cleanup::service(app.clone()),
    ));
    tokio::spawn(webagent_issue_reporting::system::system_task(
        api::tool_use_totals::service(app.clone()),
    ));
    tokio::spawn(api::mail::service(app.clone()));
    // Browser notifications: one sender per push service and the hourly clean-up.
    webagent_push::start(&app);
    tokio::spawn(webagent_issue_reporting::system::system_task(
        webagent_app_messages_host::service(app.clone()),
    ));
    tokio::spawn(webagent_issue_reporting::system::system_task(
        api::loop_stall::service(app.clone()),
    ));
    tokio::spawn(crate::access_jobs::tier_end_service(app.clone()));
    tokio::spawn(crate::access_jobs::help_alerts_service(app.clone()));
    tokio::spawn(webagent_outside_agents_host::service(app.clone()));
    tokio::spawn(webagent_outside_protocols::service(
        app.clone(),
        &api::outside_port::Chats,
        &webagent_outside_protocols::Network,
        webagent_push::public_origin,
    ));
    // #519: counts how a read-only look judges the agents, before such looks decide anything.
    let looked = app.store.clone();
    tokio::spawn(webagent_issue_reporting::system::system_task(async move {
        let began = std::time::Instant::now();
        let counts = crate::agent_storage::look::after_start(&looked).await;
        tracing::info!(
            ?counts,
            seconds = began.elapsed().as_secs(),
            "Read-only look at the agents' databases ended"
        );
    }));
    tokio::spawn(api::embed::widget_trial_service(app.clone()));
    #[cfg(unix)]
    tokio::spawn(webagent_issue_reporting::system::system_task(
        api::host_admin::watch(app.clone()),
    ));
    // The production watch reaches the root host helper over a Unix socket.
    #[cfg(unix)]
    tokio::spawn(webagent_issue_reporting::system::system_task(
        api::host_admin::production_watch(app.clone()),
    ));
    // The build audit watch starts the auditor chats the build broker asks for.
    #[cfg(all(unix, feature = "administrator"))]
    tokio::spawn(webagent_issue_reporting::system::system_task(
        api::audit_watch::watch(app.clone()),
    ));
    tokio::spawn(webagent_issue_reporting::system::system_task(
        api::supply_chain::watch(app.clone()),
    ));
    tokio::spawn(webagent_issue_reporting::system::system_task(
        api::watch_memory(app.clone()),
    ));
    webagent_issue_reporting::system::spawn(
        webagent_configuration::paths::state(),
        webagent_store_host::issue_consent::consent(app.store.clone()),
    );
    tokio::spawn(webagent_issue_reporting::system::system_task(
        api::release_memory_automatically(app.stop.clone()),
    ));
    #[cfg(all(unix, feature = "server-bins"))]
    let billing = tokio::spawn(futures_util::FutureExt::boxed(billing::service(
        app.clone(),
        version,
    )));
    let shutdown = app.clone();
    serve_http(listener, router(app.clone()), async move {
        let mut signal = webagent_platform::signal::terminate().expect("signal handler");
        tokio::select! {_=signal.recv()=>{},_=tokio::signal::ctrl_c()=>{},_=stop.cancelled()=>{}}
        shutdown.ready.store(false, Ordering::Release);
        shutdown.stop.cancel();
    })
    .await;
    app.stop.cancel();
    #[cfg(feature = "administrator")]
    let _ = administrator_watch.await;
    let _ = notification_relay.await;
    // It answers what it is handling and clears the offers before the databases close.
    #[cfg(all(unix, feature = "server-bins"))]
    let _ = billing.await;
    if close_pools {
        app.store.pool.close().await;
        app.store.agent_pool.close().await;
        app.provider.drain_records().await;
        app.store.app_pool.close().await;
    }
    Ok(())
}

/// How long a connection may take to send a request head, and how long an idle keep-alive
/// connection stays open: hyper runs this timer whenever it waits for the next request head.
const HTTP_HEADER_READ_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(30);
/// Connections served at once; further clients wait in the listen backlog until one closes.
const HTTP_MAX_CONNECTIONS: usize = 4096;

/// Serve the API like `axum::serve` (HTTP/1, `ConnectInfo`, upgrades)
/// plus what it lacks: a header-read and keep-alive idle timeout and a connection cap, so slow or idle
/// clients cannot hold descriptors forever. Request bodies have their own timeout
/// (`api::router`). After `shutdown`, open connections finish their current requests; an upgraded one ends with the process.
async fn serve_http(
    listener: tokio::net::TcpListener,
    router: axum::Router,
    shutdown: impl std::future::Future<Output = ()>,
) {
    use hyper_util::rt::{TokioIo, TokioTimer};
    use tower::ServiceExt;
    let mut builder = hyper::server::conn::http1::Builder::new();
    builder
        .timer(TokioTimer::new())
        .header_read_timeout(HTTP_HEADER_READ_TIMEOUT);
    // Every connection holds a receiver, so the sender knows when the last one closed.
    let (stop, stopping) = tokio::sync::watch::channel(());
    let permits = Arc::new(Semaphore::new(HTTP_MAX_CONNECTIONS));
    tokio::pin!(shutdown);
    loop {
        let permit = tokio::select! {
            permit = permits.clone().acquire_owned() => match permit {
                Ok(permit) => permit,
                Err(_) => break,
            },
            () = &mut shutdown => break,
        };
        let (stream, remote) = tokio::select! {
            accepted = listener.accept() => match accepted {
                Ok(accepted) => accepted,
                // Out of descriptors or a reset handshake: wait as axum::serve does, then retry.
                Err(_) => {
                    tokio::time::sleep(std::time::Duration::from_secs(1)).await;
                    continue;
                }
            },
            () = &mut shutdown => break,
        };
        let router = router.clone();
        let service = hyper::service::service_fn(move |mut request: hyper::Request<_>| {
            request
                .extensions_mut()
                .insert(axum::extract::ConnectInfo(remote));
            router.clone().oneshot(request)
        });
        let connection = builder
            .serve_connection(TokioIo::new(stream), service)
            .with_upgrades();
        let mut stopping = stopping.clone();
        tokio::spawn(async move {
            tokio::pin!(connection);
            tokio::select! {
                _ = &mut connection => {}
                _ = stopping.changed() => {
                    connection.as_mut().graceful_shutdown();
                    let _ = connection.await;
                }
            }
            drop(permit);
        });
    }
    drop(listener);
    drop(stopping);
    let _ = stop.send(());
    stop.closed().await;
}

#[cfg(test)]
mod serve_http_tests {
    use super::*;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    /// A handler sees who connected and may take the connection over; a stop lets what is going
    /// on finish and takes no new connections.
    #[tokio::test]
    async fn serves_requests_and_upgrades_until_it_is_stopped() {
        use axum::routing::get;
        let caller = |axum::extract::ConnectInfo(at): axum::extract::ConnectInfo<
            std::net::SocketAddr,
        >| async move { at.to_string() };
        let echo = |mut request: axum::extract::Request| async move {
            let near = request
                .extensions_mut()
                .remove::<hyper::upgrade::OnUpgrade>()
                .unwrap();
            tokio::spawn(async move {
                let mut near = hyper_util::rt::TokioIo::new(near.await.unwrap());
                let mut two = [0; 2];
                near.read_exact(&mut two).await.unwrap();
                near.write_all(&two).await.unwrap();
            });
            (
                axum::http::StatusCode::SWITCHING_PROTOCOLS,
                [("connection", "upgrade"), ("upgrade", "echo")],
            )
        };
        let router = axum::Router::new()
            .route("/", get(caller))
            .route("/echo", get(echo));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let at = listener.local_addr().unwrap();
        let (stop, stopped) = tokio::sync::oneshot::channel::<()>();
        let served = tokio::spawn(serve_http(listener, router, async move {
            let _ = stopped.await;
        }));

        let mut plain = tokio::net::TcpStream::connect(at).await.unwrap();
        let from = plain.local_addr().unwrap().to_string();
        plain
            .write_all(b"GET / HTTP/1.1\r\nhost: app\r\nconnection: close\r\n\r\n")
            .await
            .unwrap();
        let mut answer = String::new();
        plain.read_to_string(&mut answer).await.unwrap();
        assert!(answer.starts_with("HTTP/1.1 200 ") && answer.ends_with(&from));

        let mut live = tokio::net::TcpStream::connect(at).await.unwrap();
        live.write_all(
            b"GET /echo HTTP/1.1\r\nhost: app\r\nconnection: upgrade\r\nupgrade: echo\r\n\r\nhi",
        )
        .await
        .unwrap();
        let mut answer = String::new();
        live.read_to_string(&mut answer).await.unwrap();
        assert!(answer.starts_with("HTTP/1.1 101 ") && answer.ends_with("\r\n\r\nhi"));

        stop.send(()).unwrap();
        tokio::time::timeout(Duration::from_secs(5), served)
            .await
            .unwrap()
            .unwrap();
        assert!(tokio::net::TcpStream::connect(at).await.is_err());
    }
}

// Root host state completes native adapters without teaching Engine authentication fields.
#[derive(Clone)]
struct EngineHostState {
    pub(crate) login_attempts: webagent_accounts::LoginAttempts,
    pub(crate) secure: bool,
    pub(crate) chat_preferences_path: PathBuf,
    pub(crate) message_api_token_hash: Option<[u8; 32]>,
    pub(crate) build_socket: PathBuf,
}
impl EngineHostState {
    pub(crate) fn new(app: &App) -> Self {
        Self {
            login_attempts: app.login_attempts.clone(),
            secure: app.secure,
            chat_preferences_path: app.chat_preferences_path.clone(),
            message_api_token_hash: app.message_api_token_hash,
            build_socket: app.build_socket.clone(),
        }
    }
}
impl EngineHostState {
    pub(crate) fn app(
        &self,
        view: webagent_engine::runtime::native::View<
            '_,
            crate::store::Store,
            loop_runtime::NativeSchemas,
            abilities::Catalog,
            shared_chat::SessionAccess,
        >,
    ) -> App {
        App {
            store: view.store.clone(),
            abilities: view.catalog.clone(),
            chat_actor: view.actor.map(str::to_owned),
            chat_access: view.binding.cloned(),
            // Tool calls run for the session's actor, never as a request's caller.
            identity: None,
            runtime: view.handles.runtime.clone(),
            runtime_path: view.handles.runtime_path.clone(),
            compaction_config_path: view.handles.compaction_config_path.clone(),
            gate: view.handles.gate.clone(),
            active: view.handles.active.clone(),
            slots: view.handles.slots.clone(),
            ready: view.handles.ready.clone(),
            stop: view.handles.stop.clone(),
            control_dir: view.handles.control_dir.clone(),
            provider: view.provider.clone(),
            refresh: view.refresh.clone(),
            login: view.login.clone(),
            tool_socket: view.tool_socket.to_owned(),
            build_socket: view.build_socket.to_owned(),
            login_attempts: self.login_attempts.clone(),
            secure: self.secure,
            chat_preferences_path: self.chat_preferences_path.clone(),
            message_api_token_hash: self.message_api_token_hash,
        }
    }
}

#[cfg(test)]
mod engine_host_tests {
    use super::*;

    #[tokio::test]
    async fn current_native_view_overrides_captured_host_defaults() {
        let (_captured_root, captured) = crate::runtime_tests::fixture().await;
        let (_current_root, current) = crate::runtime_tests::fixture().await;
        let host = EngineHostState::new(&captured);
        let handles = webagent_engine::runtime::Handles {
            runtime: current.runtime.clone(),
            runtime_path: current.runtime_path.clone(),
            compaction_config_path: current.compaction_config_path.clone(),
            control_dir: current.control_dir.clone(),
            gate: current.gate.clone(),
            active: current.active.clone(),
            slots: current.slots.clone(),
            ready: current.ready.clone(),
            stop: current.stop.clone(),
        };
        let reconstructed = host.app(webagent_engine::runtime::native::View {
            store: (&current.store),
            catalog: &current.abilities,
            actor: Some("current-actor"),
            binding: None,
            handles: &handles,
            provider: &current.provider,
            refresh: &current.refresh,
            login: &current.login,
            tool_socket: &current.tool_socket,
            build_socket: &current.build_socket,
        });
        assert_eq!(reconstructed.store.root, current.store.root);
        assert_ne!(reconstructed.store.root, captured.store.root);
        assert_eq!(reconstructed.chat_actor.as_deref(), Some("current-actor"));
        assert!(reconstructed.chat_access.is_none());
        assert!(Arc::ptr_eq(&reconstructed.abilities, &current.abilities));
        assert!(Arc::ptr_eq(&reconstructed.runtime, &current.runtime));
        assert!(reconstructed
            .login_attempts
            .shares_state_with(&captured.login_attempts));
    }
}

/// Environment variables of the retired diagnostics browser-login bridge (removed 2026-11-23).
/// Old containers may still carry them; they are ignored.
const RETIRED_ENVIRONMENT: [&str; 2] = ["V3_BROWSER_LOGIN_TOKEN", "V3_BROWSER_LOGIN_CALLER_ID"];

/// Warn once, naming only the variables (never their values), when retired ones are present.
/// Returns the names it warned about.
pub(crate) fn warn_retired_environment(present: impl Fn(&str) -> bool) -> Vec<&'static str> {
    let names: Vec<&'static str> = RETIRED_ENVIRONMENT
        .into_iter()
        .filter(|name| present(name))
        .collect();
    if !names.is_empty() {
        tracing::warn!(
            variables = %names.join(", "),
            "Ignoring retired environment variables; the diagnostics browser-login bridge was removed"
        );
    }
    names
}
