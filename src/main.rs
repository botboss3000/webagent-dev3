//! The v3 executable has three roles: API (accepts work), loop (executes it),
//! and health (checks that the loop is alive). Start with docs/code-tour.md
//! for a plain-language path from a message to its single published reply.
#[cfg(all(feature = "linked-context", feature = "live-context"))]
compile_error!("Choose exactly one engine mode: linked-context or live-context");
#[cfg(not(any(feature = "linked-context", feature = "live-context")))]
compile_error!("Choose an engine mode: linked-context or live-context");
use webagent_access as access;
use webagent_usage as usage;
mod abilities;
use webagent_native_catalog::ability_drift;
mod ability_plugins;
#[path = "../crates/modules/access/host/policy.rs"]
mod access_policy;
#[path = "../crates/modules/access/host/repository.rs"]
mod access_store;
#[cfg(test)]
#[path = "api/accounts/acceptance_tests.rs"]
mod account_acceptance_tests;
mod accounts;
#[path = "../crates/modules/actions/host/actions.rs"]
mod actions;
#[cfg(feature = "administrator")]
mod administrator_services;
// Per-agent storage is the `webagent-agents-host-storage` crate (root split A1).
use webagent_agents_host_storage as agent_storage;
#[path = "../crates/modules/agents/host/api.rs"]
mod agents_api;
mod background_tasks;
#[path = "../crates/modules/access/host/capabilities.rs"]
mod capabilities;
#[path = "../crates/modules/chat/host/agent_config.rs"]
mod chat_config;
#[path = "../crates/modules/chat/host/chat_images.rs"]
mod chat_images;
#[cfg(test)]
#[path = "engine/context/accounting.rs"]
mod context_accounting;
mod diagnostics;
#[path = "engine/components.rs"]
mod engine_components;
#[path = "../crates/modules/engine/host/mod.rs"]
mod engine_runtime;
use engine_runtime::EngineAppExt;
// The model methods of `App` (root split M1); files that glob-import the root see them.
use webagent_app_models::ModelsAppExt;
#[path = "engine/sandbox.rs"]
mod engine_sandbox;
#[path = "../crates/modules/extensions/host/plugins.rs"]
mod extension_plugins;
#[cfg(all(feature = "local-worker", feature = "administrator"))]
mod find_eval;
#[path = "../crates/modules/chat/host/followup_queue.rs"]
mod followup_queue;
#[path = "gates/controls.rs"]
mod gate_controls;
#[path = "gates/mod.rs"]
mod gate_registry;
mod live_assets;
mod live_files;
mod logging;
#[path = "runtime_config.rs"]
mod loop_runtime;
#[path = "../crates/modules/chat/host/main_chat.rs"]
mod main_chat;
#[path = "../crates/modules/extensions/host/mcp/mod.rs"]
mod mcp;
mod model_discovery;
#[cfg(feature = "live-context")]
mod module_services;
#[path = "../crates/modules/extensions/host/modules.rs"]
mod modules;
mod optimization;
mod optimization_prompt;
use webagent_native_catalog::optimization_settings;
#[path = "api/accounts/guest_retention.rs"]
mod guest_retention;
#[path = "engine/tools/batch.rs"]
mod parallel_batch;
#[path = "../crates/modules/engine/host/services.rs"]
mod services;
#[path = "../crates/modules/chat/host/session_messaging.rs"]
mod session_messaging;
#[path = "../crates/modules/chat/host/session_naming/mod.rs"]
mod session_naming;
// Shared conversation access is the `webagent-app-chat-access` crate (root split T3.1).
use webagent_app_chat_access as shared_chat;
#[path = "../crates/modules/chat/host/shared_projection.rs"]
mod shared_projection;
mod source_control;
mod tool_execution;
mod tool_match_eval;
mod usage_reports;
#[path = "api/user.rs"]
mod user_api;
mod wake;
// Accounts storage methods on `Store` (through `Deref` to `StoreCore`).
use webagent_accounts_host::AccountsStore;
#[path = "engine/context/compaction.rs"]
mod context_compaction;
use webagent_files::attachments;
#[path = "../crates/modules/models/host/account_catalog.rs"]
mod account_catalog;
#[path = "../crates/modules/browser/host/browser.rs"]
mod browser;
use webagent_cloudflare_host as cloudflare;
#[path = "engine/context/assembly.rs"]
mod context_assembly;
#[path = "engine/context/assets.rs"]
mod context_assets;
#[path = "engine/context/input.rs"]
mod context_input;
#[path = "gates/protocol.rs"]
mod gate_protocol;
use webagent_git_hosts_host as git_hosts;
#[path = "../crates/modules/models/host/harness_bridge.rs"]
mod harness_bridge;
#[path = "engine/context/memory.rs"]
mod memory;
// Model selection storage is the `webagent-models-host-storage` crate (root split M0).
use webagent_models_host_storage as model_selection;
#[path = "access_jobs.rs"]
mod access_jobs;
#[path = "../crates/modules/access/host/credential_authorization.rs"]
mod credential_authorization;
#[path = "../crates/modules/models/host/api/selection.rs"]
mod model_selection_api;
#[cfg(test)]
mod multi_loop_tests;
#[path = "../crates/modules/models/host/platform_catalog.rs"]
mod platform_catalog;
#[path = "../crates/modules/models/host/provider/mod.rs"]
mod provider;
#[path = "engine/output/publication.rs"]
mod publication;
#[path = "engine/context/retained_recall.rs"]
mod retained_recall;
#[cfg(test)]
mod revision_shadow_tests;
#[cfg(test)]
mod runtime_tests;
#[path = "storage/mod.rs"]
mod store;
#[path = "api/progress.rs"]
mod task_progress;
#[path = "engine/context/tool_output.rs"]
mod tool_output;
#[path = "engine/tools/mod.rs"]
mod tools;
// Access and account handlers (root split T3.2' AA1).
#[cfg(test)]
#[path = "access_test_prelude.rs"]
mod access_test_prelude;
#[cfg(test)]
#[path = "access_moved_tests/account_management.rs"]
mod account_management_moved_tests;
#[cfg(all(test, unix, feature = "server-bins"))]
#[path = "access_moved_tests/billing/mod.rs"]
mod billing_moved_tests;
#[cfg(test)]
#[path = "access_moved_tests/catalog_costs.rs"]
mod catalog_costs_moved_tests;
#[cfg(test)]
#[path = "access_moved_tests/owner_dashboard.rs"]
mod owner_dashboard_moved_tests;
#[cfg(test)]
#[path = "access_moved_tests/personal_reach.rs"]
mod personal_reach_moved_tests;
#[cfg(test)]
#[path = "access_moved_tests/phase3_api.rs"]
mod phase3_api_moved_tests;
#[cfg(test)]
#[path = "access_moved_tests/plus_tier.rs"]
pub(crate) mod plus_tier_moved_tests;
#[cfg(test)]
#[path = "access_moved_tests/registration.rs"]
mod registration_moved_tests;
#[cfg(test)]
#[path = "access_moved_tests/request_limits.rs"]
mod request_limits_moved_tests;
// The agent owner's Dashboard and the Plan panel's tier.
use webagent_app_access::{
    account_authentication, account_management, owner_dashboard, phase3_api, registration,
    request_limits,
};
// The outgoing billing connection: Unix server builds only (absent from Core, Windows, Android).
#[cfg(all(unix, feature = "server-bins"))]
use webagent_app_access::billing;
#[path = "../crates/modules/webapp/host/ui_pages.rs"]
mod ui_pages;
mod workflow;
use anyhow::{anyhow, Result};
use axum::{
    extract::{DefaultBodyLimit, Path, Query, Request},
    http::{HeaderMap, HeaderValue, StatusCode},
    middleware::{self, Next},
    response::{
        sse::{Event, KeepAlive},
        IntoResponse, Response, Sse,
    },
    routing::{get, post, put},
    Json, Router,
};
use serde::Deserialize;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    collections::HashMap,
    convert::Infallible,
    fs::{File, OpenOptions},
    io::Write,
    path::PathBuf,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use store::Store;
// Root-local Store extension traits (inherent impl blocks that still need root code).
use store::{
    BackgroundTaskStoreExt, ContextAssetsStoreExt, EngineRepositoryExt, ManagerStoreExt,
    ModuleRecordsStoreExt,
};
use tokio::sync::{Mutex, RwLock, Semaphore};
use tokio_util::sync::CancellationToken;
use uuid::Uuid;
use webagent_store_host::run_observation::ObservedRunSave;

// Shared state stays at crate root so API and loop modules use one authority.
include!("app.rs");
include!("ability_state.rs");
mod api;
use api::*;
#[path = "engine/loop/mod.rs"]
mod agent_loop;
#[path = "../crates/modules/manager/host/mod.rs"]
mod manager;
use agent_loop::*;
/// The local tool worker's own process modes, which start without the async runtime's
/// threads; `None` for every other role.
#[cfg(feature = "local-worker")]
fn local_worker_mode(mode: Option<&str>) -> Option<i32> {
    use webagent_worker::{browser, git, launch, runner, terminal};
    // Git runs this executable as its credential prompt (GIT_ASKPASS) with this marker.
    if std::env::var_os("V3_GIT_ASKPASS").is_some_and(|marker| marker == "1") {
        return Some(git::askpass::main());
    }
    let spec = || std::env::args().nth(2).unwrap_or_default();
    Some(match mode? {
        // The container launcher sets up and starts every process of the web container.
        "--launch" => launch::run(),
        "--terminal-supervisor" => terminal::supervise(&spec()),
        // One chat session's private browser; it builds its own single-threaded runtime.
        "--browser-session" => browser::session::run(),
        // The browser container's service, which runs those sessions for the worker.
        "--browser-host" => browser::host::run(&spec()),
        // The per-command and per-plugin supervisors.
        "--tool-runner" => runner::supervise(&spec()),
        "--plugin-runner" => runner::supervise_plugin(&spec()),
        // One File Manager Git request, run by the build broker as the operator (stream D3).
        "--checkout-git" => git::manager::run_stdin(),
        _ => return None,
    })
}

/// Launcher mode: `webagent-v3 --sandbox-exec PROGRAM [ARGS...]` confines itself with the
/// Engine sandbox for PROGRAM (`engine_sandbox::prepare`/`apply`, the same boundary a
/// pre-exec hook applies) and replaces itself with PROGRAM. The loop starts replaceable
/// reducers through it so it never forks its own large process for them.
const SANDBOX_EXEC: &str = "--sandbox-exec";

/// Fail closed: without Unix there is no sandbox to apply, so PROGRAM is never run unconfined.
#[cfg(not(unix))]
fn sandbox_exec() -> i32 {
    2
}

#[cfg(unix)]
fn sandbox_exec() -> i32 {
    use std::os::unix::process::CommandExt;
    let mut arguments = std::env::args_os().skip(2);
    let Some(program) = arguments.next().map(std::path::PathBuf::from) else {
        return 2;
    };
    let sandbox = match engine_sandbox::prepare(&program) {
        Ok(sandbox) => sandbox,
        Err(_) => return 3,
    };
    let mut command = std::process::Command::new(&program);
    command
        .args(arguments)
        .env_clear()
        .env("PATH", "/usr/bin:/bin")
        .current_dir("/");
    // SAFETY: preparation allocated the path rules above; the hook only applies that
    // Landlock/seccomp/descriptor fence before exec, as `reducer_process` did in the loop.
    unsafe {
        command.pre_exec(move || sandbox.apply());
    }
    // `exec` returns only on failure.
    let _ = command.exec();
    4
}

// Choose one role for this process. The API serves requests; the loop owns
// recovery and execution; health only checks a recent loop heartbeat.
/// MEMORY-SECRECY R3: every Rust heap allocation of every role goes through this wrapper; it
/// wipes freed blocks only when `process.allocator.wipe_on_free` switched it on at the top of
/// `main` (off: one relaxed atomic load per free).
#[global_allocator]
static ALLOCATOR: webagent_system::wipe::WipeOnFree<std::alloc::System> =
    webagent_system::wipe::WipeOnFree(std::alloc::System);

fn main() -> Result<()> {
    // The isolated document reader: before any app start-up (no settings, keys or database);
    // its parent cleared the environment and descriptors and set the limits
    // (crates/modules/extract).
    if std::env::args_os()
        .nth(1)
        .is_some_and(|mode| mode == "--extract")
    {
        std::process::exit(webagent_extract::child::run(std::env::args().nth(2)));
    }
    // MEMORY-SECRECY: before anything reads a key or a message, keep this process's memory out
    // of crash dumps: no core file for any role or anything it starts. The roles started
    // without a mode argument (API, loop, the loop supervisor and its loops, health, desktop)
    // are also made non-dumpable. The worker, browser and service modes keep the dumpable
    // flag: they start commands that set their own `/proc/self/oom_score_adj` before `exec`,
    // which a non-dumpable parent's child may not (see `keep_memory_out_of_dumps`).
    let serves_requests = std::env::args().nth(1).is_none();
    if let Err(error) = webagent_platform::process::keep_memory_out_of_dumps(serves_requests) {
        // Refuse to start rather than run with secrets that a crash could write to disk.
        return Err(anyhow!("crash-dump protection unavailable: {error}"));
    }
    // MEMORY-SECRECY (DATA-11): the orchestration API token leaves the environment before any
    // role or mode branches off, so nothing this process starts inherits it and its bytes in
    // the environment block are zeroed; only its hash (or the refusal text for an invalid
    // value, reported where the API reads it, as before) is kept.
    // SAFETY: no thread exists yet: no runtime, pool or logger has started above this line.
    let token =
        unsafe { webagent_platform::process::take_environment_secret(c"V3_MESSAGE_API_TOKEN") };
    webagent_accounts::take_message_api_token(token);
    if std::env::args().nth(1).as_deref() == Some(SANDBOX_EXEC) {
        std::process::exit(sandbox_exec());
    }
    #[cfg(feature = "local-worker")]
    if let Some(code) = local_worker_mode(std::env::args().nth(1).as_deref()) {
        std::process::exit(code);
    }
    // API-TASK-BOUND: each blocking thread is one task against the container's limit, so the
    // pool is bounded by `process.max_blocking_threads` from the live settings file (read
    // before the runtime exists; a malformed file is refused by Store::open with its own
    // message).
    let roots = webagent_configuration::live::roots();
    // MEMORY-BOUND: `process.allocator` before any thread or runtime exists (arenas made
    // before it keep glibc's values). An invalid or unreadable value keeps glibc's own values
    // and is reported here, once.
    // MEMORY-SECRECY R3: the freed-memory wipe and glibc's perturb byte come from the same
    // section; an invalid value leaves both off.
    let (wipe_on_free, perturb_byte) = webagent_storage::settings::start_wipe(&roots)
        .unwrap_or_else(|error| {
            eprintln!("process.allocator wipe settings ignored, left off: {error:#}");
            (false, 0)
        });
    let (arena_max, trim_threshold_bytes) = webagent_storage::settings::start_allocator(&roots)
        .unwrap_or_else(|error| {
            eprintln!("process.allocator ignored, glibc defaults kept: {error:#}");
            (0, 0)
        });
    if let Err(reason) = webagent_system::memory::apply(webagent_system::memory::AllocatorSetting {
        arena_max,
        trim_threshold_bytes,
        perturb_byte,
        wipe_on_free,
    }) {
        eprintln!("process.allocator: {reason}, glibc defaults kept for those");
    }
    // MEMORY-BOUND M1b: the automatic release of kept free memory, read once; an invalid value
    // leaves it off and is reported here, once.
    match webagent_storage::settings::start_auto_release(&roots) {
        Ok((enabled, interval_seconds, min_free_bytes)) => {
            webagent_system::memory::set_auto_release(webagent_system::memory::AutoRelease {
                enabled,
                interval_seconds,
                min_free_bytes,
            });
        }
        Err(error) => eprintln!("process.allocator.auto_release ignored, left off: {error:#}"),
    }
    let blocking_threads = webagent_storage::settings::start_blocking_threads(&roots);
    webagent_storage::pool::set_max_blocking_threads(blocking_threads);
    tokio::runtime::Builder::new_multi_thread()
        .max_blocking_threads(blocking_threads)
        .enable_all()
        .build()?
        .block_on(run_process())
}
#[cfg(test)]
mod tests {
    use super::*;
    // DISPATCH-DIGEST-PARITY: streaming must retain the historical buffered
    // JSON fingerprint, including Unicode, escaping, nested data and empty arrays.
    #[test]
    fn streaming_digest_matches_buffered_json() {
        for value in [
            json!([]),
            json!({"text":"é\n\"quoted\"","nested":[null,true,42]}),
            json!({"output":"x".repeat(65536)}),
        ] {
            assert_eq!(
                digest(&value),
                hex::encode(Sha256::digest(serde_json::to_vec(&value).unwrap()))
            );
        }
    }
    #[test]
    fn arguments_digest_changes_with_action() {
        assert_ne!(
            digest(&json!({"command":"echo hello"})),
            digest(&json!({"command":"rm file"}))
        );
    }
    #[test]
    fn consumed_tool_result_advances_once() {
        let mut r = json!({"input":[],"pending":{"call_id":"c"},"call_index":0});
        append_tool(&mut r, &json!({"output":"done"})).unwrap();
        assert_eq!(r["call_index"], 1);
        assert!(r["pending"].is_null());
        assert_eq!(r["input"][0]["call_id"], "c");
    }
}
