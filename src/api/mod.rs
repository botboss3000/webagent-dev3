//! HTTP admission, administration, and routing. Rust checks authority before a run is queued.
#[path = "../../crates/modules/chat/host/api/people_messages.rs"]
mod people_messages;
#[path = "../../crates/modules/chat/host/api/shared_chat.rs"]
pub(crate) mod shared_chat;
#[path = "../../crates/modules/chat/host/api/shared_staff.rs"]
pub(crate) mod shared_staff;
use super::*;
#[cfg(test)]
mod access_route_tests;
mod admin;
mod auth;
#[path = "../../crates/modules/chat/host/api/sessions.rs"]
pub(crate) mod chat_sessions;
#[cfg(test)]
mod client_accounts_guard_tests;
#[path = "../../crates/modules/chat/host/api/conversation_history.rs"]
pub(crate) mod conversation_history;
pub(crate) mod credential_routes;
#[path = "../../crates/modules/chat/host/api/designer.rs"]
pub(crate) mod designer;
pub(crate) mod embed;
pub(crate) mod loop_stall;
mod optional_auth;
#[cfg(test)]
mod push_route_tests;
#[cfg(test)]
mod request_state_tests;
#[cfg(test)]
pub(crate) mod route_guard_table;
#[cfg(test)]
mod route_guard_tests;
pub(crate) mod sessions;
#[cfg(test)]
mod state_extractor_guard_tests;
use crate::store::StoreRootExt;
pub(crate) use conversation_history::*;
pub(crate) mod ability_admin;
mod ability_drift;
#[path = "../../crates/modules/models/host/api/account_catalog.rs"]
mod account_models;
#[cfg(feature = "administrator")]
mod administrator;
pub(crate) mod agent_members;
#[path = "../../crates/modules/webapp/host/agent_pages.rs"]
mod agent_pages;
#[path = "../../crates/modules/webapp/host/agent_sidebar.rs"]
mod agent_sidebar;
#[cfg(feature = "administrator")]
mod app_defaults;
#[path = "../../crates/modules/webapp/host/app_pages.rs"]
mod app_pages;
#[path = "../../crates/modules/configuration/host/app_settings.rs"]
mod app_settings;
#[cfg(feature = "administrator")]
mod build_dashboard;
pub(crate) mod git_hosts;
/// Without the Administrator tier its route groups are empty and the Builds view reports
/// the broker unavailable.
#[cfg(not(feature = "administrator"))]
mod administrator {
    use super::*;
    pub(super) fn session_router() -> Router<App> {
        Router::new()
    }
}
#[cfg(not(feature = "administrator"))]
mod app_defaults {
    use super::*;
    pub(super) fn admin_router() -> Router<App> {
        Router::new()
    }
}
#[cfg(not(feature = "administrator"))]
mod build_dashboard {
    use super::*;
    pub(super) fn admin_router() -> Router<App> {
        Router::new()
    }
    pub(crate) async fn list(State(_): State<App>) -> Api {
        Err(ApiError(
            StatusCode::NOT_FOUND,
            "The build broker needs the Administrator tier".into(),
        ))
    }
}
#[cfg(test)]
mod admission_tests;
#[path = "../../crates/modules/administration/host/api/audit_rerun.rs"]
pub(crate) mod audit_rerun;
pub(crate) mod build_tasks;
pub(crate) mod chat;
#[path = "../../crates/modules/chat/host/api/chat_controls.rs"]
mod chat_controls;
#[path = "../../crates/modules/inference/host/composer.rs"]
pub(crate) mod composer;
#[cfg(test)]
mod composer_tests;
#[path = "../../crates/modules/chat/host/api/context_remedy.rs"]
pub(crate) mod context_remedy;
pub(crate) mod direct_messages;
mod engine_components;
#[path = "../../crates/modules/files/host/api/file_manager.rs"]
mod file_manager;
#[path = "../../crates/modules/chat/host/api/followup_queue.rs"]
pub(crate) mod followup_queue;
// The root host helper is a Linux service reached over a Unix socket.
#[path = "../../crates/modules/administration/host/api/audit_watch.rs"]
pub(crate) mod audit_watch;
#[cfg(all(unix, feature = "administrator"))]
#[path = "../../crates/modules/administration/host/api/build_audits.rs"]
mod build_audits;
#[path = "../../crates/modules/webapp/host/feedback.rs"]
mod feedback;
#[cfg(unix)]
#[path = "../../crates/modules/administration/host/api/host_admin.rs"]
pub(crate) mod host_admin;
#[path = "../../crates/modules/inference/host/service.rs"]
pub(crate) mod inference;
#[path = "../../crates/modules/issue_reporting/host/api.rs"]
pub(crate) mod issues_admin;
#[cfg(all(unix, feature = "administrator"))]
#[path = "../../crates/modules/administration/host/api/lessons.rs"]
mod lessons;
#[path = "../../crates/modules/configuration/host/api.rs"]
pub(crate) mod live_configuration;
#[cfg(all(unix, feature = "administrator"))]
#[path = "../../crates/modules/administration/host/api/live_preview.rs"]
pub(crate) mod live_preview;
mod loop_settings;
#[path = "../../crates/modules/notifications/host/mail.rs"]
pub(crate) mod mail;
pub(crate) mod media_lane;
#[path = "../../crates/modules/chat/host/api/message_admission.rs"]
pub(crate) mod message_admission;
#[path = "../../crates/modules/models/host/api/platform_catalog.rs"]
mod model_catalog;
pub(crate) mod model_usage;
#[path = "../../crates/modules/notifications/host/api.rs"]
pub(crate) mod notifications;
#[path = "../../crates/modules/chat/host/api/outside_calls_port.rs"]
pub(crate) mod outside_calls_port;
#[path = "../../crates/modules/chat/host/api/outside_port.rs"]
pub(crate) mod outside_port;
#[path = "../../crates/modules/chat/host/api/panel_answer.rs"]
pub(crate) mod panel_answer;
#[cfg(all(unix, feature = "administrator"))]
#[path = "../../crates/modules/administration/host/api/performance.rs"]
mod performance;
pub(crate) mod repository;
#[path = "../../crates/modules/chat/host/api/saved_approvals_page.rs"]
pub(crate) mod saved_approvals_page;
mod service_admin;
#[cfg(test)]
#[path = "../../crates/modules/chat/host/api/session_deletion_tests.rs"]
mod session_deletion_tests;
#[path = "../../crates/modules/chat/host/api/session_messaging.rs"]
pub(crate) mod session_messaging;
#[path = "../../crates/modules/chat/host/api/session_stop.rs"]
pub(crate) mod session_stop;
#[path = "../../crates/modules/files/host/api/storage_cleanup.rs"]
pub(crate) mod storage_cleanup;
#[path = "../../crates/modules/administration/host/api/supply_chain.rs"]
pub(crate) mod supply_chain;
mod system;
#[path = "../../crates/modules/chat/host/api/tool_use_totals.rs"]
pub(crate) mod tool_use_totals;
pub(crate) use system::{release_memory_automatically, watch_memory};
#[path = "../../crates/modules/chat/host/api/task_list.rs"]
pub(crate) mod task_list;
#[path = "../../crates/modules/chat/host/api/tool_approval.rs"]
pub(crate) mod tool_approval;
#[path = "../../crates/modules/files/host/api/uploads.rs"]
pub(crate) mod uploads;
#[path = "../../crates/modules/media/host/voice.rs"]
mod voice;
mod wiki;
pub(crate) use admin::*;
pub(crate) use auth::*;
pub(crate) use chat::*;
pub(crate) use chat_controls::*;
pub(crate) use chat_sessions::*;
pub(crate) use sessions::*;
pub(crate) use tool_approval::approval;
pub(crate) use uploads::{attachment_get, upload, upload_content, upload_delete, upload_describe};
pub(crate) use voice::*;
// CONTEXT-CONFIG AUTHORITY: one validated live file (`live-files.json`); saves go
// through the broker. Model boundaries reread it; existing runs keep their history.
async fn context_config_get(State(app): State<App>) -> Api {
    let config = crate::context_compaction::Config::read(&app.compaction_config_path)?;
    let value = serde_json::to_value(config).map_err(anyhow::Error::from)?;
    Ok(Json(json!({"config":value,"digest":crate::digest(&value)})))
}
async fn context_config_put(State(app): State<App>, Json(body): Json<Value>) -> Api {
    let expected = body["expected_digest"]
        .as_str()
        .filter(|s| s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit()))
        .ok_or_else(|| bad("Expected context configuration digest required"))?;
    let config: crate::context_compaction::Config = serde_json::from_value(body["config"].clone())
        .map_err(|_| bad("Invalid context configuration"))?;
    config
        .validate()
        .map_err(|_| bad("Invalid context configuration"))?;
    let _guard = app.gate.lock().await;
    let current = crate::context_compaction::Config::read(&app.compaction_config_path)?;
    if crate::digest(&serde_json::to_value(current).map_err(anyhow::Error::from)?) != expected {
        return Err(conflict(
            "Context configuration changed; reload before saving",
        ));
    }
    if app.compaction_config_path.is_relative() {
        let relative = app
            .compaction_config_path
            .to_str()
            .ok_or_else(|| anyhow!("Invalid live path"))?;
        let bytes = crate::live_files::current(relative, 64 * 1024)?;
        let body = crate::live_files::pretty(
            &serde_json::to_value(&config).map_err(anyhow::Error::from)?,
        )?;
        crate::live_files::save(&app, relative, &body, &bytes)
            .await
            .map_err(|_| conflict("Context configuration changed; reload before saving"))?;
    } else {
        config.persist(&app.compaction_config_path)?;
    }
    let value = serde_json::to_value(config).map_err(anyhow::Error::from)?;
    Ok(Json(json!({"config":value,"digest":crate::digest(&value)})))
}

/// Host Admin decides the root host helper's requests, a Linux service on a Unix socket.
/// Admin > Performance tracker; empty without the Administrator tier on Unix.
fn performance_routes() -> Router<App> {
    #[cfg(all(unix, feature = "administrator"))]
    return performance::admin_router();
    #[cfg(not(all(unix, feature = "administrator")))]
    Router::new()
}

/// Admin > Builds > Lessons; empty without the Administrator tier on Unix.
fn lessons_routes() -> Router<App> {
    #[cfg(all(unix, feature = "administrator"))]
    return lessons::admin_router();
    #[cfg(not(all(unix, feature = "administrator")))]
    Router::new()
}

/// The live preview's routes; empty without the Administrator tier on Unix.
fn live_preview_routes() -> Router<App> {
    #[cfg(all(unix, feature = "administrator"))]
    return live_preview::admin_router();
    #[cfg(not(all(unix, feature = "administrator")))]
    Router::new()
}

/// One build's audits on its card; empty without the Administrator tier on Unix.
fn build_audit_routes() -> Router<App> {
    #[cfg(all(unix, feature = "administrator"))]
    return build_audits::admin_router();
    #[cfg(not(all(unix, feature = "administrator")))]
    Router::new()
}

/// What administrators do with billing (Unix server builds; none elsewhere).
fn billing_admin_routes() -> Router<App> {
    #[cfg(all(unix, feature = "server-bins"))]
    return crate::billing::admin_router();
    #[cfg(not(all(unix, feature = "server-bins")))]
    Router::new()
}

fn host_admin_routes() -> Router<App> {
    let routes = Router::new();
    #[cfg(unix)]
    let routes = routes
        .route("/admin/host/requests", get(host_admin::requests))
        .route(
            "/admin/host/requests/{id}/decision",
            post(host_admin::decide),
        )
        .route("/admin/host/allow", post(host_admin::allow))
        .route("/admin/host/files/revoke", post(host_admin::files_revoke));
    routes
}

pub(super) fn router(app: App) -> Router {
    let event_aliases = Router::new()
        .route("/admin/events", get(notifications::read))
        .route("/admin/events/stream", get(notifications::stream))
        .route_layer(middleware::from_fn_with_state(app.clone(), admin_auth))
        .route_layer(middleware::from_fn_with_state(app.clone(), auth));
    // The token is verified first (outer layer), then counted.
    let messaging = user_api::messaging_router()
        .route_layer(middleware::from_fn_with_state(
            app.clone(),
            crate::request_limits::messaging,
        ))
        .route_layer(middleware::from_fn_with_state(
            app.clone(),
            message_api_auth,
        ));
    let admin_api = Router::new()
        .merge(diagnostics::router())
        .nest("/admin/system", system::router())
        .route(
            "/admin/event-readers",
            get(notifications::readers).post(notifications::issue_reader),
        )
        .route(
            "/admin/event-readers/{id}",
            axum::routing::delete(notifications::revoke_reader),
        )
        .route("/admin/events", get(notifications::read))
        .route("/admin/events/stream", get(notifications::stream))
        .route("/admin/alerts", get(notifications::alerts))
        .route("/admin/alerts/read", post(notifications::read_alerts))
        .route("/admin/mail", get(mail::status))
        .route("/admin/mail/test", post(mail::send_test))
        .route("/admin/modules", get(crate::modules::admin_list))
        .route("/admin/modules/{id}", post(crate::modules::lifecycle))
        .route("/status", get(overview))
        .route("/settings", put(settings))
        .route("/admin/configuration", get(live_configuration::list))
        .route("/admin/config-files", get(live_configuration::files_list))
        .route(
            "/admin/config-files/{*path}",
            get(live_configuration::file_get).put(live_configuration::file_put),
        )
        .route(
            "/admin/configuration/{id}",
            get(live_configuration::get_config).put(live_configuration::put_config),
        )
        .route(
            "/admin/publication/status",
            get(live_configuration::publication),
        )
        .route(
            "/admin/app-settings/encryption",
            get(app_settings::read).put(app_settings::update),
        )
        .route("/admin/engine-components", get(engine_components::read))
        .route(
            "/admin/engine-components/{id}",
            put(engine_components::update),
        )
        .route(
            "/admin/loop-runtime",
            get(loop_settings::read).put(loop_settings::update),
        )
        .route(
            "/admin/context-compaction",
            get(context_config_get).put(context_config_put),
        )
        .nest(
            "/admin/access",
            phase3_api::router().merge(crate::agents_api::admin_router()),
        )
        .nest("/admin/services", service_admin::router())
        .nest("/admin/models/catalog", model_catalog::router())
        .nest("/admin/issues", issues_admin::router())
        .route(
            "/admin/usage/models/analytics",
            get(model_usage::admin_analytics).delete(model_usage::admin_clear),
        )
        .route("/admin/usage/models/totals", get(model_usage::admin_totals))
        .route("/admin/actions", get(admin_actions))
        .route(
            "/admin/actions/{user}/{id}/resolve",
            post(admin_action_resolve),
        )
        .route("/admin/usage/models/undo", post(model_usage::admin_undo))
        .route(
            "/admin/access/registration",
            get(registration::access_mode).put(registration::set_mode),
        )
        .route(
            "/workflow/policy",
            get(workflow_policy_get).put(workflow_policy_set),
        )
        .route("/agents/{id}/model", get(agent_model).put(agent_model_set))
        .route("/abilities", get(ability_catalog))
        .route("/provider/login", post(provider_start))
        .route("/provider/logout", post(provider_logout))
        .route("/control", put(control))
        .route("/file-manager", post(file_manager::action))
        .route("/admin/ability-drift", get(ability_drift::read))
        .route("/admin/ability-drift/dismiss", post(ability_drift::dismiss))
        .route("/admin/ability-drift/rebuild", post(ability_drift::rebuild))
        .merge(build_dashboard::admin_router())
        .merge(performance_routes())
        .merge(lessons_routes())
        .merge(live_preview_routes())
        .merge(build_audit_routes())
        .merge(billing_admin_routes())
        .merge(app_defaults::admin_router())
        .route("/admin/guard/probe", post(guard_probe))
        .merge(host_admin_routes())
        .merge(webagent_push::admin_router())
        .merge(webagent_app_messages_host::admin_router())
        .route_layer(middleware::from_fn_with_state(app.clone(), admin_auth));
    // Model handlers enforce tenant authority themselves; all retain browser auth and CSRF.
    let api = Router::new()
        // Browser Extension: the chat panel links the extension to whoever is signed in.
        .route("/browser/link-code", post(crate::browser::link_code))
        // Configuration composer: the page's settings matched to a request, then one confirmed save.
        .route("/config/propose", post(composer::propose))
        .route("/config/apply", post(composer::apply))
        .route("/config/settings", get(composer::settings))
        // Send feedback: any signed-in caller's report goes to the feedback relay as an issue.
        .route("/feedback", post(feedback::submit))
        .route("/browser/devices", get(crate::browser::devices))
        .route(
            "/browser/devices/{id}",
            axum::routing::delete(crate::browser::revoke),
        )
        // Browser Extension: a member's per-site agreements for shared agents (Manage account).
        .route("/browser/consents", get(crate::browser::consents))
        .route(
            "/browser/consents/{id}",
            post(crate::browser::allow_consent).delete(crate::browser::remove_consent),
        )
        // Browser Control: the chat's Allow site panel answer (allow, once or dismiss).
        .route("/browser/site-request", post(crate::browser::decide_site))
        // Browser Control: the caller's saved site sign-ins, listed and removed on the abilities page.
        .route("/browser/sites", get(crate::browser::sites))
        .route(
            "/browser/sites/{id}",
            axum::routing::delete(crate::browser::forget_site),
        )
        // The browser inside the app: a sign-in the person saves for the server browser.
        .route("/browser/page/sign-in", post(crate::browser::page_sign_in))
        // Every signed-in caller reads the Wiki; its handlers keep writes to administrators.
        .route("/wiki", get(wiki::list))
        .route("/wiki/search", get(wiki::search))
        .route("/wiki/articles", post(wiki::create))
        .route("/wiki/articles/{slug}", get(wiki::get).patch(wiki::change))
        .route("/wiki/articles/{slug}/history", get(wiki::history))
        .route("/wiki/articles/{slug}/backlinks", get(wiki::backlinks))
        .route("/wiki/revisions/{id}", get(wiki::revision))
        .merge(diagnostics::ui_trace_router())
        .route(
            "/modules/{id}/assets/{asset}",
            get(crate::ui_pages::module_asset),
        )
        .route("/modules/{id}/status", get(crate::modules::status_api))
        .route("/modules/{id}/call", post(crate::modules::call_api))
        .merge(administrator::session_router())
        // A one-time link that opens a preview at its separate address (docs/page-previews.md).
        .route(
            "/sessions/{sid}/page-preview",
            post(crate::ui_pages::page_preview_open),
        )
        .nest(
            "/models",
            model_selection_api::router().merge(crate::agents_api::router()),
        )
        .route(
            "/models/me/catalog",
            get(account_models::read).put(account_models::save),
        )
        .route(
            "/models/me/catalog/default",
            put(account_models::set_default),
        )
        .route(
            "/models/me/catalog/entries/{entry}",
            axum::routing::delete(account_models::delete_entry),
        )
        .route(
            "/models/me/models",
            get(account_models::own_models).put(account_models::save_own_models),
        )
        .route(
            "/models/me/credentials",
            get(account_models::own_credentials)
                .put(account_models::own_credential_save)
                .delete(account_models::own_credential_delete),
        )
        .route(
            "/models/me/credentials/load",
            post(account_models::own_credential_load),
        )
        .route(
            "/models/me/connections/{id}/key",
            post(account_models::connection_key).delete(account_models::connection_key_delete),
        )
        .route(
            "/models/me/connections/{id}/authorization",
            post(account_models::connection_authorize),
        )
        .route(
            "/models/me/connections/{id}/authorization/reset",
            post(account_models::connection_authorization_reset),
        )
        .route(
            "/models/me/connections/{id}/discover",
            // #462: it calls the provider with the saved key, so it is a POST; the old GET says so.
            post(account_models::connection_discover).get(replaced_by_post),
        )
        .route("/models/agents/{id}/adoptions", post(account_models::adopt))
        .route(
            "/agents/{id}/context-composition",
            get(ability_admin::composition),
        )
        .route(
            "/agents/{id}/context-composition/revision",
            get(ability_admin::composition_revision),
        )
        .route("/agents/{id}/slots", get(ability_admin::slots))
        .route(
            "/agents/{id}/slots/{name}/versions",
            get(ability_admin::slot_versions).delete(ability_admin::slot_versions_delete),
        )
        .route(
            "/agents/{id}/slots/{name}/versions/{seq}",
            get(ability_admin::slot_version),
        )
        .route(
            "/agents/{id}/slots/{name}/versions/{seq}/restore",
            post(ability_admin::slot_restore),
        )
        .route(
            "/agents/{id}/slots/{name}",
            get(ability_admin::slot)
                .put(ability_admin::slot_put)
                .delete(ability_admin::slot_delete),
        )
        .route("/agents/{id}/mcp", get(crate::mcp::read))
        .route("/agents/{id}/mcp/search", post(crate::mcp::search))
        .route("/agents/{id}/mcp/inspect", post(crate::mcp::inspect))
        .route(
            "/agents/{id}/mcp/connections/{connection}",
            put(crate::mcp::put).delete(crate::mcp::remove),
        )
        .route(
            "/agents/{id}/source-control/sites",
            get(crate::source_control::settings_get),
        )
        .route(
            "/agents/{id}/source-control/sites/{site}",
            put(crate::source_control::settings_put),
        )
        .route("/agents/{id}/repository-connections", get(repository::read))
        .route(
            "/agents/{id}/repository-connections/{connection}",
            put(repository::put),
        )
        .route("/agents/{id}/abilities", get(ability_admin::read))
        .route(
            "/agents/{id}/abilities/{ability}/settings",
            put(ability_admin::settings_set),
        )
        .route(
            "/agents/{id}/abilities/effective",
            get(ability_admin::level_view),
        )
        .route(
            "/agents/{id}/ability-permissions",
            put(ability_admin::permissions_set),
        )
        .route(
            "/agents/{id}/capability-levels/{level}",
            put(ability_admin::level_set),
        )
        .route(
            "/agents/{id}/members/{user}/capability-level",
            put(ability_admin::member_set),
        )
        .route(
            "/agents/{id}/abilities/{ability}/skill-visibility",
            put(ability_admin::skill_set),
        )
        .route(
            "/agents/{id}/abilities/{ability}/skill-content",
            get(ability_admin::skill_content),
        )
        .route(
            "/agents/{id}/abilities/{ability}/skills/{skill}/content",
            get(ability_admin::skill_named_content),
        )
        .route(
            "/agents/{id}/abilities/{ability}/skills/{skill}/visibility",
            put(ability_admin::skill_named_set),
        )
        .route(
            "/agents/{id}/abilities/{ability}/tools/{tool}/skill-content",
            get(ability_admin::tool_skill_content),
        )
        .route(
            "/agents/{id}/abilities/{ability}/tools/{tool}/mode",
            put(ability_admin::tool_set),
        )
        .route(
            "/agents/{id}/abilities/{ability}/tools/{tool}/execution",
            put(ability_admin::execution_set),
        )
        .route(
            "/agents/{id}/abilities/{ability}/tools/{tool}/result-deduplication",
            put(ability_admin::result_deduplication_set),
        )
        .route(
            "/user/agent-page-favorites",
            get(agent_pages::read).put(agent_pages::save),
        )
        .route(
            "/user/app-page-favorites",
            get(app_pages::read).put(app_pages::save),
        )
        .route(
            "/user/agent-sidebar",
            get(agent_sidebar::read).put(agent_sidebar::save),
        )
        .route(
            "/agents/{id}/embed",
            get(embed::config_get).put(embed::config_put),
        )
        .route(
            "/agents/{id}/embed/triggers",
            get(embed::triggers_get).put(embed::triggers_put),
        )
        .route("/embed/challenges/{id}", get(embed::challenge_info))
        .route("/embed/authorize", post(embed::authorize))
        .route(
            "/embed/credentials/{id}",
            axum::routing::delete(embed::revoke),
        )
        .route(
            "/agents/{id}/ui-elements",
            get(tools::core_elements::page_read),
        )
        .route(
            "/agents/{id}/ui-elements/{scope}/{name}",
            axum::routing::delete(tools::core_elements::page_delete),
        )
        .route(
            "/sessions/{sid}/ui-elements/{scope}/{name}",
            get(tools::core_elements::session_element),
        )
        .route(
            "/sessions/{sid}/ui-elements/{scope}/{name}/frame",
            get(tools::core_elements::session_frame),
        )
        .route(
            "/agents/{id}/saved-scripts",
            get(tools::core_scripts::page_read),
        )
        .route(
            "/agents/{id}/saved-scripts/proposals/{proposal}",
            post(tools::core_scripts::page_decide),
        )
        .route(
            "/agents/{id}/saved-scripts/scripts/{name}",
            axum::routing::delete(tools::core_scripts::page_delete),
        )
        .route(
            "/agents/{id}/saved-approvals",
            get(saved_approvals_page::read),
        )
        .route(
            "/agents/{id}/saved-approvals/{entry}",
            post(saved_approvals_page::change),
        )
        .route("/agents/{id}/tool-use", get(saved_approvals_page::tool_use))
        .route(
            "/core/vault/{sid}/{name}",
            post(tools::core_vault::save)
                .layer(DefaultBodyLimit::max(16384))
                .delete(tools::core_vault::dismiss),
        )
        .route(
            "/git-hosts/grants",
            get(git_hosts::read).post(git_hosts::create),
        )
        .route("/git-hosts/grants/dismiss", post(git_hosts::dismiss))
        .route(
            "/git-hosts/grants/{id}",
            axum::routing::delete(git_hosts::remove).patch(git_hosts::update),
        )
        .route("/git-hosts/access", post(git_hosts::create_page))
        .route(
            "/git-hosts/credentials/{name}/check",
            post(git_hosts::check_token),
        )
        .route("/git-hosts/credentials/{name}", post(git_hosts::save_token))
        .route(
            "/core/webhooks/{id}/setup",
            get(tools::core_webhooks::setup),
        )
        .route(
            "/core/webhooks/{id}/token",
            post(tools::core_webhooks::new_token),
        )
        .route(
            "/core/webhooks/{id}/token/show",
            post(tools::core_webhooks::show_token),
        )
        .route(
            "/usage/models/analytics",
            get(model_usage::analytics).delete(model_usage::clear),
        )
        .route("/usage/models/reset", post(model_usage::reset))
        .route("/usage/models/undo", post(model_usage::undo))
        .route("/usage/models/totals", get(model_usage::totals))
        .route("/auth/me", get(me_at))
        .route("/auth/ui-config", get(chat_ui_config_revalidated))
        .route("/auth/profile", put(update_profile))
        .route("/auth/time-zone", put(update_time_zone))
        .route(
            "/auth/session-policy",
            get(session_policy).put(update_session_policy),
        )
        .route("/auth/sessions", get(list_auth_sessions))
        .route(
            "/auth/sessions/{id}",
            axum::routing::delete(revoke_auth_session),
        )
        .route("/auth/change-password", post(change_password))
        .route(
            "/auth/email",
            get(email_view).put(email_request).delete(email_remove),
        )
        .route("/auth/email/resend", post(email_resend))
        .route("/auth/reauth", post(auth_reauth))
        .route("/auth/second-factors", get(auth_second_factors))
        .route("/auth/totp/setup", post(auth_totp_setup))
        .route("/auth/totp/enable", post(auth_totp_enable))
        .route("/auth/totp", axum::routing::delete(auth_totp_disable))
        .route("/auth/recovery-codes", post(auth_recovery_codes))
        .route(
            "/auth/reauth/passkey-options",
            post(auth_reauth_passkey_options),
        )
        .route("/auth/passkeys", get(auth_passkeys))
        .route(
            "/auth/passkeys/register/options",
            post(auth_passkey_register_options),
        )
        .route(
            "/auth/passkeys/register/finish",
            post(auth_passkey_register_finish),
        )
        .route(
            "/auth/passkeys/{id}",
            axum::routing::patch(auth_passkey_rename).delete(auth_passkey_remove),
        )
        .route("/auth/logout", post(logout))
        .merge(user_api::router())
        .merge(webagent_push::router())
        .merge(webagent_app_messages_host::router())
        .merge(webagent_outside_agents_host::signed_in_router())
        // The browser on an agent's Browser page (docs/browser-page.md).
        .merge(webagent_browser_relay::router())
        // The Shop ability's connection page (docs/shop.md).
        .merge(webagent_shop_host::router())
        // Sign-in from a client's own website (docs/website-sign-in.md).
        .merge(appcore_client_pass_host::connection::router())
        .route("/embed/{id}/sign-out", post(embed::sign_out))
        .merge(agent_members::router())
        .merge(issues_admin::script_errors_router())
        .merge(issues_admin::proposals_router())
        .merge(self::shared_chat::router())
        .merge(self::shared_staff::router())
        .merge(self::people_messages::router())
        .merge(admin_api)
        // Dependency scan card: administrators only, 404 to everyone else.
        .merge(supply_chain::router(&app))
        .route_layer(middleware::from_fn_with_state(app.clone(), auth));
    let web = webagent_webapp::pages::release_web_root();
    Router::new()
        .merge(event_aliases)
        .route("/api/v3/pages/catalog", get(ui_pages::catalog))
        .route("/embed/{id}", get(embed::page))
        // The chat for the browser extension's side panel; framed only by the caller's own linked extension.
        .route(
            "/panel",
            get(crate::browser::panel).layer(middleware::from_fn_with_state(
                app.clone(),
                optional_auth::optional,
            )),
        )
        // The app's chat files, resolved for a profile and the signed-in caller's agent; before the plain `/config/web/{*path}` route below.
        .route(
            "/config/web/chat/{file}",
            get(crate::chat_config::resolved).layer(middleware::from_fn_with_state(
                app.clone(),
                optional_auth::optional,
            )),
        )
        // A chat look's background pictures, for everyone who sees the chat (website visitors too).
        .route(
            "/chat-images/{agent}/{file}",
            get(crate::chat_images::serve),
        )
        .route("/wiki", get(wiki::public_index))
        .route("/wiki/{slug}", get(wiki::public_article))
        .route("/api/v3/embed/{id}/descriptor", get(embed::descriptor))
        .route("/api/v3/embed/{id}/challenge", post(embed::challenge))
        .route("/api/v3/embed/{id}/guest", post(embed::guest))
        .route("/api/v3/embed/{id}/resume", post(embed::resume))
        .route("/api/v3/embed/redeem", post(embed::redeem))
        .route(
            "/api/v3/embed/{id}/identify",
            post(embed::identify).layer(DefaultBodyLimit::max(MAX_IDENTIFY_BODY)),
        )
        .route(
            "/api/v3/core/webhook-receive/{id}",
            post(tools::core_webhooks::receive).layer(DefaultBodyLimit::max(16384)),
        )
        .route("/api/v3/auth/login", post(login))
        // Browser notifications: the stop route, without a sign-in (webagent-push).
        .merge(webagent_push::public_router())
        // A live connection of the browser in a website's chat, by its one-use ticket.
        .merge(webagent_browser_relay::public_router())
        // Sign-in of outside agents' apps (docs/outside-agents.md).
        .merge(webagent_outside_agents_host::public_router())
        // What outside agents use this app's agents by; every request brings its own token.
        .merge(webagent_outside_protocols::router(
            &outside_port::Chats,
            &outside_calls_port::Tools,
            webagent_push::public_origin,
        ))
        .merge(webagent_outside_protocols::a2a_router(
            &outside_port::Chats,
            &webagent_outside_protocols::Network,
            webagent_push::public_origin,
        ))
        .route(
            "/api/v3/harness-bridge/next",
            post(crate::harness_bridge::next),
        )
        .route(
            "/api/v3/harness-bridge/reply",
            post(crate::harness_bridge::reply),
        )
        .route(
            "/api/v3/harness-bridge/ack",
            post(crate::harness_bridge::ack),
        )
        .route(
            "/api/v3/harness-bridge/progress",
            post(crate::harness_bridge::progress),
        )
        .route(
            "/api/v3/harness-bridge/pair",
            post(crate::harness_bridge::pair),
        )
        .route(
            "/api/v3/harness-bridge/harness-bridge.py",
            get(crate::harness_bridge::client_script),
        )
        .route("/api/v3/browser/link", post(crate::browser::link))
        .route("/api/v3/browser/unlink", post(crate::browser::unlink))
        .route("/api/v3/browser/next", post(crate::browser::next))
        .route("/api/v3/browser/ack", post(crate::browser::ack))
        .route("/api/v3/browser/result", post(crate::browser::result))
        .route(
            "/api/v3/browser/sign-in",
            post(crate::browser::extension_sign_in),
        )
        .route("/api/v3/auth/register", post(registration::register))
        .route(
            "/api/v3/auth/guest-login",
            post(self::shared_chat::guest_login),
        )
        // The join page of an invitation link: signed in or not.
        .route(
            "/api/v3/chat-invitations/preview",
            post(self::shared_chat::preview).layer(middleware::from_fn_with_state(
                app.clone(),
                optional_auth::optional,
            )),
        )
        .route("/api/v3/auth/access-mode", get(registration::access_mode))
        // The plans and their limits, for the landing page and the Plans page; the same for everyone.
        .route("/api/v3/plans", get(webagent_app_access::plans::plans))
        .route("/api/v3/auth/setup-status", get(setup_status))
        .route("/api/v3/auth/setup-admin", post(setup_admin))
        .route("/api/v3/auth/email/verify", post(email_verify))
        .route("/api/v3/auth/password-reset", post(password_reset))
        .route(
            "/api/v3/auth/password-reset/confirm",
            post(password_reset_confirm),
        )
        .route(
            "/api/v3/auth/login/second-factor",
            post(login_second_factor),
        )
        .route(
            "/api/v3/auth/login/second-factor/passkey-options",
            post(login_second_factor_passkey_options),
        )
        .route(
            "/api/v3/auth/passkeys/login/options",
            post(passkey_login_options),
        )
        .route(
            "/api/v3/auth/passkeys/login/finish",
            post(passkey_login_finish),
        )
        .nest("/api/v3", api)
        .nest("/api/v3/admin/messaging", messaging)
        .route(
            "/health/live",
            get(|| async { Json(json!({"status":"alive"})) }),
        )
        .route(
            "/health/ready",
            get(|State(app): State<App>| async move {
                let healthy = app.ready.load(Ordering::Acquire)
                && sqlx::query("SELECT 1").execute(&app.store.app_pool).await.is_ok()
                && sqlx::query("SELECT 1").execute(&app.store.accounts_pool).await.is_ok()
                && sqlx::query("SELECT 1").execute(&app.store.pool).await.is_ok()
                && sqlx::query("SELECT 1").execute(&app.store.agent_pool).await.is_ok()
                // Every loop is live; their count also routes this process's wake hints.
                && match app.store.loops_ready().await {
                    Ok(Some(loops)) => {webagent_engine::partition::set_routes(loops); true}
                    _ => false,
                };
                (
                    if healthy {
                        StatusCode::OK
                    } else {
                        StatusCode::SERVICE_UNAVAILABLE
                    },
                    Json(json!({"ready":healthy,"catalog_version":app.abilities.version()})),
                )
            }),
        )
        .merge(webagent_webapp::pages::routes(&web))
        .layer(middleware::from_fn_with_state(
            app.clone(),
            ui_pages::live_preview_layer,
        ))
        .layer(DefaultBodyLimit::max(2 * 1024 * 1024))
        // A body that sends nothing for 30 s ends (each received frame restarts the timer).
        .layer(tower_http::timeout::RequestBodyTimeoutLayer::new(
            std::time::Duration::from_secs(30),
        ))
        .layer(middleware::from_fn_with_state(
            app.clone(),
            crate::request_limits::per_address,
        ))
        // Outside every route: the preview address reaches none of them, and its page calls
        // do not use up the person's own request allowance.
        .layer(middleware::from_fn({
            let app = app.clone();
            move |request: Request, next: Next| {
                ui_pages::preview_address_gate(app.clone(), request, next)
            }
        }))
        .layer(middleware::from_fn(diagnostics::http_errors))
        // Outside it, so the whole request with its error note runs in one task.
        .layer(middleware::from_fn(
            webagent_host_core::finish_account_changes,
        ))
        // `secure` is the same switch that marks the session cookie Secure (V3_SECURE_COOKIE).
        .layer(middleware::from_fn({
            let secure = app.secure;
            move |request: Request, next: Next| async move {
                let public_widget_module = public_widget_file(request.uri().path());
                // Static UI code is the same for every account: let the browser keep it and
                // revalidate each use (a body-less 304 when unchanged), so a page load stops
                // re-downloading every module while a page release still applies at once.
                // Everything else, including generated JSON and API data, is never stored.
                let path = request.uri().path();
                let content_policy = webagent_webapp::pages::content_policy(path);
                let static_code = path.starts_with("/web/")
                    && [".js", ".css", ".svg", ".png", ".woff2"]
                        .iter()
                        .any(|ext| path.ends_with(ext));
                // A file named with a stamp of the running release (`?v=`, see
                // web/shell/version.js) never changes under that URL, so the browser keeps it
                // without asking again; a new release bumps the stamps. A tab a live preview left
                // open asks under the stamp of that preview: such a file keeps revalidating.
                let picture = path.starts_with("/chat-images/");
                let stamp = webagent_webapp::web_stamps::value(request.uri().query())
                    .filter(|_| static_code && ui_pages::release_files(request.headers()))
                    .map(str::to_owned);
                let mut response = next.run(request).await;
                // What a live preview answered is never kept: the release has the same addresses.
                let previewed = response.extensions().get::<ui_pages::Previewed>().is_some();
                // A chat look's picture never changes under its link either.
                let stamped = picture
                    || match stamp {
                        Some(stamp) => webagent_webapp::web_stamps::given(&stamp).await,
                        None => false,
                    };
                if public_widget_module {
                    response
                        .headers_mut()
                        .insert("access-control-allow-origin", HeaderValue::from_static("*"));
                }
                let policy = cache_policy(
                    static_code && !previewed,
                    stamped && !previewed,
                    response.headers().contains_key("etag") && !previewed,
                    response.status(),
                );
                response
                    .headers_mut()
                    .insert("cache-control", HeaderValue::from_static(policy));
                response.headers_mut().insert(
                    "x-content-type-options",
                    HeaderValue::from_static("nosniff"),
                );
                // A page may ask for the stricter one (`/handover`).
                if !response.headers().contains_key("referrer-policy") {
                    response
                        .headers_mut()
                        .insert("referrer-policy", HeaderValue::from_static("same-origin"));
                }
                if !response.headers().contains_key("content-security-policy") {
                    response.headers_mut().insert(
                        "content-security-policy",
                        HeaderValue::from_static(content_policy),
                    );
                }
                // Browsers keep HTTPS for this host for a year; they ignore the header on plain
                // HTTP and on IP addresses, so a direct-address check is unaffected.
                add_hsts(response.headers_mut(), secure);
                response
            }
        }))
        .with_state(app)
}

/// Adds `Strict-Transport-Security` on secure deployments only, so a plain-HTTP deployment
/// (`V3_SECURE_COOKIE=false`) never tells a browser to insist on HTTPS.
fn add_hsts(headers: &mut axum::http::HeaderMap, secure: bool) {
    if secure {
        headers.insert(
            "strict-transport-security",
            HeaderValue::from_static("max-age=31536000"),
        );
    }
}

/// The files a website that shows the widget loads from its own pages, where a browser refuses a
/// module or a font without this header: the widget's code and the fonts its button may use.
fn public_widget_file(path: &str) -> bool {
    path.strip_prefix("/web/chat/widget/")
        .is_some_and(|file| !file.contains('/') && file.ends_with(".js"))
        || path.starts_with("/web/vendor/fonts/") && path.ends_with(".woff2")
}

/// The `cache-control` of a response. A stamped release UI file is kept for a year without
/// revalidation; other static UI code, and generated JSON that carries an ETag
/// (/auth/ui-config), is kept but revalidated on each use; everything else, errors included,
/// is never stored.
fn cache_policy(static_code: bool, stamped: bool, etag: bool, status: StatusCode) -> &'static str {
    let cacheable = matches!(status, StatusCode::OK | StatusCode::NOT_MODIFIED);
    if stamped && cacheable {
        "private, max-age=31536000, immutable"
    } else if (static_code || etag) && cacheable {
        "private, no-cache"
    } else {
        "no-store"
    }
}

#[cfg(test)]
mod cache_policy_tests {
    use super::*;

    #[test]
    fn websites_may_load_only_the_widget_files() {
        for path in [
            "/web/chat/widget/window.js",
            "/web/chat/widget/launcher-look.js",
            "/web/chat/widget/launcher-touch.js",
            "/web/vendor/fonts/lexend.woff2",
        ] {
            assert!(public_widget_file(path), "{path}");
        }
        for path in [
            "/web/chat/chat.js",
            "/web/chat/widget/deeper/x.js",
            "/web/vendor/fonts/fonts.css",
            "/api/v3/agents",
        ] {
            assert!(!public_widget_file(path), "{path}");
        }
    }

    #[test]
    fn only_stamped_release_files_are_immutable() {
        let ok = StatusCode::OK;
        assert_eq!(
            cache_policy(true, true, false, ok),
            "private, max-age=31536000, immutable"
        );
        assert_eq!(
            cache_policy(true, true, false, StatusCode::NOT_MODIFIED),
            "private, max-age=31536000, immutable"
        );
        // A missing stamped file is not kept, so a later release can serve it.
        assert_eq!(
            cache_policy(true, true, false, StatusCode::NOT_FOUND),
            "no-store"
        );
        assert_eq!(cache_policy(true, false, false, ok), "private, no-cache");
        assert_eq!(cache_policy(false, false, true, ok), "private, no-cache");
        assert_eq!(cache_policy(false, false, false, ok), "no-store");
    }

    #[test]
    fn hsts_is_sent_only_on_secure_deployments() {
        let mut headers = axum::http::HeaderMap::new();
        add_hsts(&mut headers, false);
        assert!(headers.get("strict-transport-security").is_none());
        add_hsts(&mut headers, true);
        assert_eq!(headers["strict-transport-security"], "max-age=31536000");
    }
}

/// A pass of 4 KB, the website's address and a guest's token.
const MAX_IDENTIFY_BODY: usize = 6 * 1024;

/// #462: a read that calls a provider with a saved credential moved from GET to POST.
async fn replaced_by_post() -> ApiError {
    ApiError(
        StatusCode::GONE,
        "This address was replaced by a POST with the request token; reload the page".into(),
    )
}
// Native Core tools arrive after persisted tool-policy/approval checks. Domain handlers still own tenant and revision admission.

pub(crate) fn core_tools_router() -> Router<App> {
    Router::new()
        .nest(
            "/models",
            model_selection_api::router().merge(crate::agents_api::router()),
        )
        .route("/agents/{id}/abilities", get(ability_admin::read))
        .route(
            "/agents/{id}/abilities/{ability}/tools/{tool}/mode",
            put(ability_admin::tool_set),
        )
        .route(
            "/agents/{id}/slots/{name}",
            get(ability_admin::slot).put(ability_admin::slot_put),
        )
        // manage_widget_triggers: the same handlers (and manager check) as the settings page.
        .route(
            "/agents/{id}/embed/triggers",
            get(embed::triggers_get).put(embed::triggers_put),
        )
        // Widget Control: the same settings handlers (and manager check) as the settings page.
        .route(
            "/agents/{id}/embed",
            get(embed::config_get).put(embed::config_put),
        )
        .merge(user_api::router())
}

/// Every user's recorded actions (`?agent=` narrows to one agent), for App → Actions.
async fn admin_actions(State(app): State<App>, Query(args): Query<HashMap<String, String>>) -> Api {
    let actions =
        crate::actions::audit_list(&app.store, args.get("agent").map(String::as_str)).await?;
    Ok(Json(serde_json::json!({"actions": actions})))
}
/// An administrator marks any user's uncertain action done or failed.
async fn admin_action_resolve(
    State(app): State<App>,
    Path((user, id)): Path<(String, String)>,
    Json(body): Json<Value>,
) -> Api {
    match crate::actions::audit_resolve(
        &app.store,
        &user,
        &id,
        body["state"].as_str().unwrap_or(""),
    )
    .await?
    {
        Some(action) => Ok(Json(serde_json::json!({"action": action}))),
        None => Err(ApiError(
            StatusCode::CONFLICT,
            "Action is not uncertain".into(),
        )),
    }
}
