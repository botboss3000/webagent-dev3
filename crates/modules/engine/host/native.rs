//! Thin reconstruction for existing foreign native handler signatures.
//! Current Engine scope/catalog/actor/binding always replace captured root defaults.
use crate::*;
use webagent_engine::runtime::native::{Call, NativeDispatch, View};

/// A native tool that refused its arguments (`invalid_arguments: ...` or
/// `missing_argument: ...`) changed nothing: report that with its reason, instead of the
/// failure the engine would treat as an unknown outcome and hold on a corrected retry.
fn argument_refusal(result: Result<Value>) -> Result<Value> {
    match result {
        Err(error) => {
            let message = error.to_string();
            match ["invalid_arguments:", "missing_argument:"]
                .iter()
                .find_map(|prefix| message.strip_prefix(prefix))
            {
                Some(reason) => Ok(json!({"status":"rejected","no_effect":true,
                    "error_kind":"invalid_arguments","output":reason.trim()})),
                None => Err(error),
            }
        }
        ok => ok,
    }
}
impl
    NativeDispatch<
        crate::store::Store,
        loop_runtime::NativeSchemas,
        abilities::Catalog,
        shared_chat::SessionAccess,
    > for super::policy::NativePolicy
{
    fn call<'a>(
        &'a self,
        view: View<
            'a,
            crate::store::Store,
            loop_runtime::NativeSchemas,
            abilities::Catalog,
            shared_chat::SessionAccess,
        >,
        request: Call,
    ) -> impl std::future::Future<Output = Result<Value>> + Send + 'a {
        async move {
            argument_refusal(
                async move {
            let app = self.host.app(view);
            let Call {
                sid,
                run_id,
                generation,
                name,
                args,
                pending_id,
                policy_version,
                cancel,
            } = request;

            #[cfg(test)]
            if name == "test_owner_purchase" {
                let run = app.run(&run_id).await?;
                return Ok(
                    json!({"status":"success","output":{"approved_for":run["requester_user_id"]}}),
                );
            }
            // Low-level native reads also have internal callers without a stored run.
            // Foreground dispatch above still requires its persisted authorization.
            let optimization_run = app
                .store
                .get(&key("run", &run_id))
                .await?
                .unwrap_or(Value::Null);
            if !crate::optimization_prompt::allows_tool(&optimization_run, &name, &args) {
                return Ok(
                    json!({"status":"denied","output":"Optimization is restricted to isolated resource experiments and cannot change prompts, skills, settings or deploy a candidate"}),
                );
            }
            if !crate::optimization_prompt::bind_task(&app, &run_id, &optimization_run, &args)
                .await?
            {
                return Ok(
                    json!({"status":"denied","output":"An explicit optimization run must reuse its single isolated task; changing task IDs cannot reset experiment budgets"}),
                );
            }
            if optimization_run["plugin_bindings"].get(&name).is_some() {
                return crate::ability_plugins::execute(
                    &app,
                    &sid,
                    &name,
                    &args,
                    &pending_id,
                    &optimization_run["plugin_bindings"][&name],
                    cancel,
                )
                .await;
            }
            let native_call = tools::native::Call {
                sid: &sid,
                run_id: &run_id,
                generation: &generation,
                pending_id: &pending_id,
            };
            if tools::native::sandbox::admin_root(&name, &args) {
                // Codebase Admin's file tools with root sandbox run through sandbox_file.
                webagent_boundary::boxed(tools::native::sandbox::execute_admin_root(
                    &tools::native_host::Host(&app),
                    native_call,
                    &name,
                    &args,
                    cancel,
                ))
                .await
            } else if crate::browser::owns(&name) {
                // Boxed so this branch does not grow the shared dispatch future's stack frame.
                Box::pin(crate::browser::execute(
                    &app,
                    native_call,
                    &name,
                    &args,
                    cancel,
                ))
                .await
            } else if crate::cloudflare::owns(&name) {
                // Boxed in every build, so this branch does not grow the shared dispatch
                // future's stack frame.
                webagent_boundary::boxed(crate::cloudflare::execute(
                    &tools::native_host::Host(&app),
                    native_call,
                    &name,
                    &args,
                    cancel,
                ))
                .await
            } else if crate::git_hosts::owns(&name) {
                // Boxed in every build, so this branch does not grow the shared dispatch
                // future's stack frame.
                webagent_boundary::boxed(crate::git_hosts::execute(
                    &tools::native_host::Host(&app),
                    native_call,
                    &name,
                    &args,
                    cancel,
                ))
                .await
            } else if tools::native::vault::owns(&name) {
                tools::native::vault::execute(
                    &tools::native_host::Host(&app),
                    native_call,
                    &name,
                    &args,
                    cancel,
                )
                .await
            } else if tools::native::human_escalation::owns(&name) {
                // Boxed in every build, so this branch does not grow the shared dispatch
                // future's stack frame.
                webagent_boundary::boxed(tools::native::human_escalation::execute(
                    &tools::native_host::Host(&app),
                    native_call,
                    &name,
                    &args,
                    cancel,
                ))
                .await
            } else if tools::native::issue_reporting::owns(&name) {
                // Boxed in every build, so this branch does not grow the shared dispatch
                // future's stack frame.
                webagent_boundary::boxed(tools::native::issue_reporting::execute(
                    &tools::native_host::Host(&app),
                    native_call,
                    &name,
                    &args,
                    cancel,
                ))
                .await
            } else if tools::native::user_messages::owns(&name) {
                webagent_boundary::boxed(tools::native::user_messages::execute(
                    &tools::native_host::Host(&app),
                    native_call,
                    &name,
                    &args,
                    cancel,
                ))
                .await
            } else if tools::native::reply_buttons::owns(&name) {
                webagent_boundary::boxed(tools::native::reply_buttons::execute(
                    &tools::native_host::Host(&app),
                    native_call,
                    &name,
                    &args,
                    cancel,
                ))
                .await
            } else if tools::native::sandbox::owns(&name) {
                // The root adds the ability's limits as trusted fields before the worker call.
                webagent_boundary::boxed(tools::native::sandbox::execute(
                    &tools::native_host::Host(&app),
                    native_call,
                    &name,
                    &args,
                    cancel,
                ))
                .await
            } else if tools::native::knowledge_files::owns(&name) {
                // Boxed in every build, so this branch does not grow the shared dispatch
                // future's stack frame.
                webagent_boundary::boxed(tools::native::knowledge_files::execute(
                    &tools::native_host::Host(&app),
                    native_call,
                    &name,
                    &args,
                    cancel,
                ))
                .await
            } else if tools::native::task_list::owns(&name) {
                // Boxed in every build, so this branch does not grow the shared dispatch
                // future's stack frame.
                webagent_boundary::boxed(tools::native::task_list::execute(
                    &tools::native_host::Host(&app),
                    native_call,
                    &name,
                    &args,
                    cancel,
                ))
                .await
            } else if tools::native::wiki::owns(&name) {
                // Boxed in every build, so this branch does not grow the shared dispatch
                // future's stack frame.
                webagent_boundary::boxed(tools::native::wiki::execute(
                    &tools::native_host::Host(&app),
                    native_call,
                    &name,
                    &args,
                    cancel,
                ))
                .await
            } else if tools::native::webhooks::owns(&name) {
                tools::native::webhooks::execute(
                    &tools::native_host::Host(&app),
                    native_call,
                    &name,
                    &args,
                    cancel,
                )
                .await
            } else if tools::native::base_extras::owns(&name) {
                tools::native::base_extras::execute(
                    &tools::native_host::Host(&app),
                    native_call,
                    &name,
                    &args,
                    cancel,
                )
                .await
            } else if tools::native::orchestration::owns(&name) {
                tools::native::orchestration::execute(
                    &tools::native_host::Host(&app),
                    native_call,
                    &name,
                    &args,
                    cancel,
                )
                .await
            } else if tools::native::app_control::owns(&name) {
                tools::native::app_control::execute(
                    &tools::native_host::Host(&app),
                    native_call,
                    &name,
                    &args,
                    cancel,
                )
                .await
            } else if tools::core_config_controller::owns(&name) {
                tools::core_config_controller::execute(
                    &app,
                    &sid,
                    &run_id,
                    &generation,
                    &pending_id,
                    &name,
                    &args,
                    cancel,
                )
                .await
            } else if tools::core_account::owns(&name) {
                tools::core_account::execute(
                    &app,
                    &sid,
                    &run_id,
                    &generation,
                    &pending_id,
                    &name,
                    &args,
                    cancel,
                )
                .await
            } else if tools::core_image_generation::owns(&name) {
                tools::core_image_generation::execute(
                    &app,
                    &sid,
                    &run_id,
                    &generation,
                    &pending_id,
                    &args,
                    cancel,
                )
                .await
            } else if tools::core_agent_management::owns(&name) {
                tools::core_agent_management::execute(
                    &app,
                    &sid,
                    &run_id,
                    &generation,
                    &pending_id,
                    &name,
                    &args,
                    cancel,
                )
                .await
            } else if tools::native::user_files::owns(&name) {
                tools::native::user_files::execute(
                    &tools::native_host::Host(&app),
                    native_call,
                    &name,
                    &args,
                    cancel,
                )
                .await
            } else if crate::session_messaging::owns(&name) {
                crate::session_messaging::execute(
                    &app,
                    &sid,
                    &run_id,
                    &generation,
                    &pending_id,
                    &name,
                    &args,
                    cancel,
                )
                .await
            } else if crate::api::designer::owns(&name) {
                crate::api::designer::execute(
                    &app,
                    &sid,
                    &run_id,
                    &generation,
                    &pending_id,
                    &name,
                    &args,
                )
                .await
            } else if matches!(name.as_str(), "prompt_slot_read" | "prompt_slot_write") {
                crate::api::sessions::execute_prompt_slot_receipted(
                    &app,
                    &name,
                    &args,
                    Some(&pending_id),
                )
                .await
            } else if name == "state_inspect" {
                match serde_json::from_value::<InspectArgs>(args) {
                    Ok(query) if validate_inspect_args(&query).is_ok() => {
                        inspect_state(&app, &sid, &query)
                            .await
                            .map(|output| json!({"status":"success","output":output}))
                    }
                    _ => {
                        Ok(json!({"status":"denied","output":"Invalid state inspection arguments"}))
                    }
                }
            } else if tools::native::mode::owns(&name) {
                tools::native::mode::execute(
                    &tools::native_host::Host(&app),
                    native_call,
                    &name,
                    &args,
                    cancel,
                )
                .await
            } else if tools::native::shop::owns(&name) {
                webagent_boundary::boxed(tools::native::shop::execute(
                    &tools::native_host::Host(&app),
                    native_call,
                    &name,
                    &args,
                    cancel,
                ))
                .await
            } else if crate::mcp::owns(&name) {
                crate::mcp::execute(&app, &sid, &name, &args, cancel).await
            } else if tools::core_scripts::owns(&name) {
                Box::pin(tools::core_scripts::execute(
                    &app,
                    native_call,
                    &name,
                    &args,
                    cancel,
                ))
                .await
            } else if tools::native::main_notes::owns(&name) {
                webagent_boundary::boxed(tools::native::main_notes::execute(
                    &tools::native_host::Host(&app),
                    native_call,
                    &name,
                    &args,
                    cancel,
                ))
                .await
            } else if crate::modules::owns_tool(&name) {
                crate::modules::tool_call(&app, &sid, &run_id, &name, &args, &pending_id, cancel)
                    .await
            } else if matches!(
                name.as_str(),
                "workspace_seed" | "source_review" | "source_patch"
            ) {
                tools::administrator::workspace_host(&app, &sid, &name, &args, None, cancel).await
            } else if let Some(ability) = tools::administrator::plugin(&name) {
                crate::extension_plugins::execute(crate::extension_plugins::Call {
                    app: &app,
                    sid: &sid,
                    run_id: &run_id,
                    generation: &generation,
                    pending: &pending_id,
                    name: &name,
                    args: &args,
                    cancel,
                    ability,
                })
                .await
            } else if tools::administrator::owns(&name) {
                tools::administrator::execute(
                    &app,
                    &sid,
                    &run_id,
                    &name,
                    &args,
                    &pending_id,
                    policy_version,
                    cancel,
                )
                .await
            } else if tools::native::task::owns(&name) {
                tools::native::task::execute(
                    &tools::native_host::Host(&app),
                    native_call,
                    &name,
                    &args,
                    cancel,
                )
                .await
            } else if tools::native::self_edit::owns(&name) {
                tools::native::self_edit::execute(
                    &tools::native_host::Host(&app),
                    native_call,
                    &name,
                    &args,
                    cancel,
                )
                .await
            } else if tools::native::recall::owns(&name) {
                tools::native::recall::execute(
                    &tools::native_host::Host(&app),
                    native_call,
                    &name,
                    &args,
                    cancel,
                )
                .await
            } else if tools::native::prompt::owns(&name) {
                tools::native::prompt::execute(
                    &tools::native_host::Host(&app),
                    native_call,
                    &name,
                    &args,
                    cancel,
                )
                .await
            } else if tools::native::context_assets::owns(&name) {
                tools::native::context_assets::execute(
                    &tools::native_host::Host(&app),
                    native_call,
                    &name,
                    &args,
                    cancel,
                )
                .await
            } else if tools::core_skills::owns(&name) {
                // Skill reads recheck current caller, agent and bundle validity; no activation.
                tools::core_skills::execute(&app, &sid, &run_id, &name, &args, cancel).await
            } else if tools::native::session::owns(&name) {
                // The authenticated runtime supplies the session; arguments cannot choose one.
                tools::native::session::execute(
                    &tools::native_host::Host(&app),
                    native_call,
                    &name,
                    &args,
                    cancel,
                )
                .await
            } else if tools::native::utilities::owns(&name) {
                // Native utilities remain behind the same live Rust authorization as worker calls.
                tools::native::utilities::execute(&name, &args, cancel).await
            } else if tools::widget_control::owns(&name) {
                tools::widget_control::execute(
                    &app,
                    &sid,
                    &run_id,
                    &generation,
                    &pending_id,
                    &name,
                    &args,
                    cancel,
                )
                .await
            } else if tools::web_search::owns(&name) {
                tools::web_search::execute(
                    &app,
                    &sid,
                    &run_id,
                    &generation,
                    &pending_id,
                    &name,
                    &args,
                    cancel,
                )
                .await
            } else if tools::native::web_access::owns(&name) {
                tools::native::web_access::execute(&name, &args, cancel).await
            } else if tools::native::decision::owns(&name) {
                // The compiled adapter resolves this session's assigned Decision model and credential.
                tools::native::decision::execute(
                    &tools::native_host::Host(&app),
                    native_call,
                    &name,
                    &args,
                    cancel,
                )
                .await
            } else if tools::native::directory_decision::owns(&name) {
                // Rust checks file_list authority before the worker returns names to Jev.
                tools::native::directory_decision::execute(
                    &tools::native_host::Host(&app),
                    native_call,
                    &name,
                    &args,
                    cancel,
                )
                .await
            } else if matches!(name.as_str(), "shell" | "python")
                && optimization_run["asset_revision"].is_string()
            {
                tools::execute_trusted(
                    &name,
                    &args,
                    &sid,
                    &app.tool_socket,
                    tools::administrator::checkout_grant(
                        &app,
                        &sid,
                        &optimization_run,
                        &name,
                        Some(json!({"codebase_revision":optimization_run["asset_revision"]})),
                    )
                    .await,
                    cancel,
                )
                .await
            } else if let Some(grant) =
                tools::administrator::checkout_grant(&app, &sid, &optimization_run, &name, None)
                    .await
            {
                // Commands Codebase Admin supplies to this run may read the live checkout;
                // the same tools from another ability stay in the workspace.
                tools::execute_trusted(&name, &args, &sid, &app.tool_socket, Some(grant), cancel)
                    .await
            } else {
                tools::execute(&name, &args, &sid, &app.tool_socket, cancel).await
            }
                }
                .await,
            )
        }
    }
    #[cfg(test)]
    fn test_purchase<'a>(
        &'a self,
        view: View<
            'a,
            crate::store::Store,
            loop_runtime::NativeSchemas,
            abilities::Catalog,
            shared_chat::SessionAccess,
        >,
        run: &'a Value,
        action: &'a Value,
        args: &'a Value,
    ) -> impl std::future::Future<Output = Result<Value>> + Send + 'a {
        async move { crate::actions::test_purchase(&self.host.app(view), run, action, args).await }
    }

    fn decision<'a>(
        &'a self,
        view: View<
            'a,
            crate::store::Store,
            loop_runtime::NativeSchemas,
            abilities::Catalog,
            shared_chat::SessionAccess,
        >,
        sid: &'a str,
        run: &'a str,
        args: &'a Value,
        cancel: CancellationToken,
    ) -> impl std::future::Future<Output = Result<Value>> + Send + 'a {
        async move {
            let app = self.host.app(view);
            crate::tools::native::decision::decide(
                &crate::tools::native_host::Host(&app),
                sid,
                run,
                args,
                cancel,
            )
            .await
        }
    }
    fn own_skill_guidance<'a>(
        &'a self,
        view: View<
            'a,
            crate::store::Store,
            loop_runtime::NativeSchemas,
            abilities::Catalog,
            shared_chat::SessionAccess,
        >,
        sid: &'a str,
        run: &'a str,
    ) -> impl std::future::Future<Output = Result<Vec<webagent_capability_contracts::Guidance>>>
           + Send
           + 'a {
        async move {
            crate::tools::core_skills::own_capability_guidance(&self.host.app(view), sid, run).await
        }
    }

    fn optimization_prepare<'a>(
        &'a self,
        view: View<
            'a,
            crate::store::Store,
            loop_runtime::NativeSchemas,
            abilities::Catalog,
            shared_chat::SessionAccess,
        >,
        sid: &'a str,
        run: &'a mut Value,
    ) -> impl std::future::Future<Output = Result<()>> + Send + 'a {
        async move { crate::optimization_prompt::prepare(&self.host.app(view), sid, run).await }
    }
    fn optimization_guidance(run: &Value) -> &str {
        crate::optimization_prompt::guidance(run)
    }
    fn chat_model_preference<'a>(
        &'a self,
        view: View<
            'a,
            crate::store::Store,
            loop_runtime::NativeSchemas,
            abilities::Catalog,
            shared_chat::SessionAccess,
        >,
        run: &'a mut Value,
    ) -> impl std::future::Future<Output = Result<bool>> + Send + 'a {
        async move {
            let app = self.host.app(view);
            crate::apply_chat_model_preference(&app, run).await
        }
    }
    fn messaging_preflight<'a>(
        &'a self,
        view: View<
            'a,
            crate::store::Store,
            loop_runtime::NativeSchemas,
            abilities::Catalog,
            shared_chat::SessionAccess,
        >,
        run: &'a mut Value,
        name: &'a str,
        args: &'a Value,
    ) -> impl std::future::Future<Output = Result<()>> + Send + 'a {
        async move {
            let app = self.host.app(view);
            crate::session_messaging::preflight(&app, run, name, args).await
        }
    }

    fn host_fingerprint<'a>(
        &'a self,
        view: View<
            'a,
            crate::store::Store,
            loop_runtime::NativeSchemas,
            abilities::Catalog,
            shared_chat::SessionAccess,
        >,
        sid: &'a str,
        run: &'a str,
        authority: &'a str,
    ) -> impl std::future::Future<Output = Result<String>> + Send + 'a {
        async move {
            crate::tools::administrator::host_fingerprint(&self.host.app(view), sid, run, authority)
                .await
        }
    }
    fn recovery_build_socket(
        &self,
        view: View<
            '_,
            crate::store::Store,
            loop_runtime::NativeSchemas,
            abilities::Catalog,
            shared_chat::SessionAccess,
        >,
    ) -> PathBuf {
        crate::tools::administrator::build_socket(&self.host.app(view))
    }
    fn replay_file_edit<'a>(
        &'a self,
        view: View<
            'a,
            crate::store::Store,
            loop_runtime::NativeSchemas,
            abilities::Catalog,
            shared_chat::SessionAccess,
        >,
        sid: &'a str,
        run: &'a str,
        name: &'a str,
        args: &'a Value,
        pending: &'a str,
    ) -> impl std::future::Future<Output = Result<Value>> + Send + 'a {
        async move {
            let app = self.host.app(view);
            // The tool path admits the call again: a revoked tool or account refuses it.
            crate::tools::administrator::execute(
                &app,
                sid,
                run,
                name,
                args,
                pending,
                0,
                CancellationToken::new(),
            )
            .await
        }
    }

    fn naming_service<'a>(
        &'a self,
        view: View<
            'a,
            crate::store::Store,
            loop_runtime::NativeSchemas,
            abilities::Catalog,
            shared_chat::SessionAccess,
        >,
    ) -> impl std::future::Future<Output = ()> + Send + 'a {
        async move { crate::session_naming::service(self.host.app(view)).await }
    }
    fn manager_service<'a>(
        &'a self,
        view: View<
            'a,
            crate::store::Store,
            loop_runtime::NativeSchemas,
            abilities::Catalog,
            shared_chat::SessionAccess,
        >,
    ) -> impl std::future::Future<Output = ()> + Send + 'a {
        async move { crate::manager::scheduler(self.host.app(view)).await }
    }
    fn modules_service<'a>(
        &'a self,
        view: View<
            'a,
            crate::store::Store,
            loop_runtime::NativeSchemas,
            abilities::Catalog,
            shared_chat::SessionAccess,
        >,
    ) -> impl std::future::Future<Output = ()> + Send + 'a {
        async move { crate::modules::service(self.host.app(view)).await }
    }
    fn followup_tick<'a>(
        &'a self,
        view: View<
            'a,
            crate::store::Store,
            loop_runtime::NativeSchemas,
            abilities::Catalog,
            shared_chat::SessionAccess,
        >,
    ) -> impl std::future::Future<Output = Result<(bool, bool)>> + Send + 'a {
        async move { crate::followup_queue::scheduler_tick(&self.host.app(view)).await }
    }

    fn messaging_revalidate<'a>(
        &'a self,
        view: View<
            'a,
            crate::store::Store,
            loop_runtime::NativeSchemas,
            abilities::Catalog,
            shared_chat::SessionAccess,
        >,
        sid: &'a str,
    ) -> impl std::future::Future<Output = Result<()>> + Send + 'a {
        async move { crate::session_messaging::revalidate(&self.host.app(view), sid).await }
    }
}

#[cfg(test)]
mod argument_refusal_tests {
    use super::argument_refusal;

    /// An argument refusal is a certain no-change with its reason; other failures stay failures.
    #[test]
    fn argument_refusals_report_no_effect() {
        let refused = argument_refusal(Err(anyhow::anyhow!(
            "invalid_arguments: site is a host such as example.com"
        )))
        .unwrap();
        assert_eq!(refused["status"], "rejected");
        assert_eq!(refused["no_effect"], true);
        assert_eq!(refused["output"], "site is a host such as example.com");
        assert!(argument_refusal(Err(anyhow::anyhow!("database locked"))).is_err());
        assert_eq!(
            argument_refusal(Ok(serde_json::json!({"status":"success"}))).unwrap()["status"],
            "success"
        );
    }
}
