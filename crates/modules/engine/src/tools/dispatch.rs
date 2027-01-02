use crate::context::abilities::Catalog;
use crate::ports::*;
use crate::runtime::{config, models::ModelRecords, ports::*, Runtime};
use crate::tools::execution as tool_execution;
use crate::tools::{self, failure, outcome};
use anyhow::{Context, Result};
use serde_json::{json, Value};
use tokio_util::sync::CancellationToken;
use webagent_access as access;

/// The tool result when the access check of a call could not be read (#605).
const ACCESS_UNREAD: &str = "Not run: the app's own database could not be read, so this call's permission could not be checked; no operation dispatched. Try again in a minute.";

/// Whether the call `pending` of `name` was decided for a browser on the person's device: the one
/// inside the app, or their own with the extension. It runs only there (`foreground_check`), so it touches nothing the execution permit protects.
fn on_persons_device(name: &str, pending: &Value) -> bool {
    use access::browser_choice::{own_name, recorded, Browser};
    own_name(name).is_some() && matches!(recorded(pending), Some(Browser::Page | Browser::Own))
}

impl<
        S: ScopedStorage
            + ModelRecords
            + ChatEffects
            + AdmissionEffects
            + NotificationEffects
            + UsageEffects
            + RunObservation
            + RunPresentation,
        C: config::SchemaCatalog,
        B: Catalog,
        A: crate::runtime::actions::Actions<S> + Clone + PartialEq,
        H: ChatAuthority<S>,
        M: ModuleBindings<S>,
        X: AgentPolicy<S>
            + NativePolicy
            + CredentialBindings<S>
            + crate::runtime::native::NativeDispatch<S, C, B, H::Binding>,
    > Runtime<S, C, B, A, H, M, X>
{
    pub fn call(
        self,
        sid: String,
        run_id: String,
        generation: String,
        name: String,
        args: Value,
        pending_id: String,
        policy_version: u64,
        cancel: CancellationToken,
    ) -> impl std::future::Future<Output = Result<tools::outcome::Outcome>> + Send {
        async move {
            let app = self;
            let start = std::time::Instant::now();
            let action = args["action"].as_str().map(str::to_owned);
            // file_edit `locate` alone runs as its focused file_read (judged as one by policy:
            // `scout::judged_as`; `call_inner` swaps it after authorization); with edit fields
            // it is refused rather than half-applied.
            let located = match tools::scout::locate_read(&args) {
                Some(Ok(read)) if name == "file_edit" => Some(read),
                Some(Err(refusal)) if name == "file_edit" => {
                    return outcome::capture(Box::pin(async move {
                        Ok(json!({"status":"failed","error_kind":"invalid_arguments","output":refusal}))
                    }))
                    .await;
                }
                _ => None,
            };
            let tool = name.clone();
            // A read call's `focus` narrows its result to the matching part (Scout).
            let (scout_tool, focus) = match &located {
                Some(read) => (
                    "file_read".to_owned(),
                    read["focus"].as_str().map(str::to_owned),
                ),
                None => (
                    name.clone(),
                    args["focus"]
                        .as_str()
                        .filter(|_| tools::scout::TOOLS.contains(&name.as_str()))
                        .map(str::to_owned),
                ),
            };
            let scout = focus.as_ref().map(|_| (app.clone(), run_id.clone()));
            let mut outcome = outcome::capture(Box::pin(app.call_inner(
                sid,
                run_id,
                generation,
                name,
                args,
                pending_id,
                policy_version,
                cancel,
            )))
            .await
            .map_err(|error| {
                failure::boundary(
                    error,
                    failure::Stage::Preparation,
                    failure::Delivery::PossiblySent,
                    start,
                )
            })?;
            match (focus, scout) {
                (Some(focus), Some((app, run_id))) => {
                    crate::send_future(app.scout(
                        &run_id,
                        &scout_tool,
                        &focus,
                        &mut outcome.content,
                    ))
                    .await;
                }
                _ => {
                    tools::scout::strip(&mut outcome.content);
                    tools::scout::suggest(&scout_tool, &mut outcome.content);
                }
            }
            if let Some(definition) = webagent_abilities::tool_definitions::get(&tool) {
                tools::arguments::add_action_hint(
                    &mut outcome.content,
                    action.as_deref(),
                    &definition.hints,
                );
            }
            Ok(outcome)
        }
    }
    fn call_inner(
        self,
        sid: String,
        run_id: String,
        generation: String,
        name: String,
        mut args: Value,
        pending_id: String,
        policy_version: u64,
        cancel: CancellationToken,
    ) -> impl std::future::Future<Output = Result<Value>> + Send {
        async move {
            let app = self;
            let visibility = crate::send_future(app.session_agent_abilities(&sid))
                .await
                .context(failure::Step::AgentAbilities)?;
            let settings = tool_execution::resolve::<A>(&visibility, &name)
                .context(failure::Step::AgentAbilities)?;
            let requested = args
                .as_object_mut()
                .and_then(|object| object.remove("_execution_mode"));
            if let Some(object) = args.as_object_mut() {
                object.remove(tools::retry_guard::REPEAT_ARG);
                object.remove(tools::retry_guard::REPEAT_REASON_ARG);
            }
            // Every path (single calls, batches, background) checks arguments here; the
            // run loop also checks before asking for approval.
            if let Some(definition) = webagent_abilities::tool_definitions::get(&name) {
                if let Err(message) = tools::arguments::check_hinted(
                    &name,
                    &definition.parameters,
                    &tools::arguments::for_schema(
                        definition.ledgered || definition.duplicate_protection.is_some(),
                        &args,
                    ),
                    definition.usage_hint.as_deref(),
                    &definition.hints,
                )
                .and_then(|()| tools::automation_approval::check(&name, &args))
                {
                    return Ok(
                        json!({"status":"rejected","error_kind":"invalid_arguments","output":message}),
                    );
                }
            }
            let mode = match (
                settings.mode.as_str(),
                requested.as_ref().and_then(Value::as_str),
            ) {
                ("foreground", None | Some("foreground")) => "foreground",
                ("background", None | Some("background")) => "background",
                ("model", None | Some("foreground")) => "foreground",
                ("model", Some("background")) => "background",
                _ => {
                    return Ok(
                        json!({"status":"denied","output":"Execution mode is not permitted by tool configuration"}),
                    )
                }
            };
            if requested.as_ref().is_some_and(|value| !value.is_string()) {
                return Ok(json!({"status":"denied","output":"Invalid execution mode"}));
            }
            // LONG-RUN S1: looked at only (chat), so the shared kept copy.
            let run = crate::send_future(app.run_fields(&run_id))
                .await
                .context(failure::Step::RunRecord)?;
            if !crate::send_future(app.chat.run_chat_exists(app.store.records(), &run))
                .await
                .context(failure::Step::Authorization)?
            {
                return Ok(
                    json!({"status":"denied","output":"The chat of this run no longer exists"}),
                );
            }
            // A direct call of an outside agent answers with its result, never a start notice.
            let mode = if crate::runtime::outside::call(&run) {
                "foreground"
            } else {
                mode
            };
            if crate::runtime::background::owns(&name) {
                return crate::send_future(
                    app.background_control(&sid, &run_id, &name, &args, cancel),
                )
                .await
                .context(failure::Step::BackgroundControl);
            }
            if mode == "background" {
                // Scout narrows only a foreground result (`call`); a background call would
                // carry the whole text it reads to no one.
                if args.get("focus").is_some() || tools::scout::judged_as(&name, &args) != name {
                    return Ok(
                        json!({"status":"denied","output":"focus and locate work only in the foreground; call again without execution_mode background"}),
                    );
                }
                if !tool_execution::background_capable(&name) {
                    return Ok(
                        json!({"status":"denied","output":"Tool does not support background execution"}),
                    );
                }
                return crate::send_future(app.background_submit(
                    &sid,
                    &run_id,
                    &generation,
                    &name,
                    &args,
                    &pending_id,
                    policy_version,
                    &settings,
                ))
                .await
                .context(failure::Step::BackgroundSubmission);
            }
            crate::send_future(app.call_foreground_value(
                sid,
                run_id,
                generation,
                name,
                args,
                pending_id,
                policy_version,
                cancel,
            ))
            .await
        }
    }
    pub fn call_foreground(
        self,
        sid: String,
        run_id: String,
        generation: String,
        name: String,
        args: Value,
        pending_id: String,
        policy_version: u64,
        cancel: CancellationToken,
    ) -> impl std::future::Future<Output = Result<tools::outcome::Outcome>> + Send {
        async move {
            let app = self;
            outcome::capture(app.call_foreground_value(
                sid,
                run_id,
                generation,
                name,
                args,
                pending_id,
                policy_version,
                cancel,
            ))
            .await
        }
    }
    async fn call_foreground_value(
        self,
        sid: String,
        run_id: String,
        generation: String,
        name: String,
        args: Value,
        pending_id: String,
        policy_version: u64,
        cancel: CancellationToken,
    ) -> Result<Value> {
        let app = self;
        let start = std::time::Instant::now();
        Box::pin(app.call_foreground_inner(
            sid,
            run_id,
            generation,
            name,
            args,
            pending_id,
            policy_version,
            cancel,
        ))
        .await
        .map_err(|error| {
            failure::boundary(
                error,
                failure::Stage::Preparation,
                failure::Delivery::PossiblySent,
                start,
            )
        })
    }
    fn call_foreground_inner(
        self,
        sid: String,
        run_id: String,
        generation: String,
        mut name: String,
        mut args: Value,
        pending_id: String,
        policy_version: u64,
        cancel: CancellationToken,
    ) -> impl std::future::Future<Output = Result<Value>> + Send {
        async move {
            let app = self;
            let agent_id = app
                .session_agent_id(&sid)
                .await
                .context(failure::Step::AgentAbilities)?;
            let visibility = app
                .session_agent_abilities(&sid)
                .await
                .context(failure::Step::AgentAbilities)?;
            let settings = tool_execution::resolve::<A>(&visibility, &name)
                .context(failure::Step::AgentAbilities)?;
            let total_budget = config::Config::<C>::read(&app.runtime_path)
                .context(failure::Step::ExecutionSlot)?
                .tools
                .max_parallel_calls;
            if cancel.is_cancelled() || app.shutoff().await.context(failure::Step::Authorization)? {
                return Err(failure::Failure::new(
                    failure::Stage::Preparation,
                    failure::Code::Cancelled,
                    failure::Delivery::NotSent,
                )
                .into());
            }
            // Optional-origin work holds a package lifetime lease through the effect.
            // Uninstall cannot complete while an already authorized external write is running.
            // LONG-RUN S1: looked at only (the module binding), so the shared kept copy.
            let binding_run = app
                .run_fields(&run_id)
                .await
                .context(failure::Step::RunRecord)?;
            let _module_lease = match app
                .modules
                .binding_lease(app.store.records(), &binding_run)
                .await
            {
                Ok(lease) => lease,
                Err(_) => {
                    return Ok(
                        json!({"status":"denied","output":"Origin module unavailable; no operation dispatched"}),
                    )
                }
            };
            let authorized = match app
                .foreground_authorized(&sid, &run_id, &generation, &name, &args, &pending_id)
                .await
            {
                Err(error) if crate::runtime::access_unreadable(&error) => {
                    return Ok(json!({"status":"denied","output":ACCESS_UNREAD}))
                }
                authorized => authorized.context(failure::Step::Authorization)?,
            };
            if !authorized {
                return Ok(
                    json!({"status":"denied","output":"Not run: the agent's settings or this user's access changed after the call was requested, and the call is no longer allowed under the current ones; no operation dispatched"}),
                );
            }
            // Authorized as the model sent it; now the Scout forms. file_edit `locate` alone runs
            // as its focused file_read. Only file_read and build_work pass `focus` on (the worker
            // adds the whole file, the broker the whole job log, for Scout); other tools never
            // see it. Background calls with focus or locate were refused in `call_inner`.
            // The call as sent, for the recheck just before execution.
            let (sent_name, sent_args) = (name.clone(), args.clone());
            if name == "file_edit" {
                if let Some(Ok(read)) = tools::scout::locate_read(&args) {
                    name = "file_read".to_owned();
                    args = read;
                }
            }
            if !matches!(name.as_str(), "file_read" | "build_work") {
                if let Some(object) = args.as_object_mut() {
                    object.remove("focus");
                }
            }
            let mut run = app.run(&run_id).await.context(failure::Step::RunRecord)?;
            let mut pending =
                crate::runtime::batch::pending_call(&run, &pending_id).unwrap_or(Value::Null);
            if crate::tools::retry_guard::needs_specific_approval(&pending)
                && pending["human_approved"] != true
            {
                return Ok(
                    json!({"status":"denied","output":"Additional matching action needs specific human authorization"}),
                );
            }
            if A::supported(&name) && pending["action_id"].is_null() {
                let _guard = app.step_hold(&run_id).await;
                run = app.run(&run_id).await.context(failure::Step::RunRecord)?;
                let batch_index = run["batch"]
                    .as_array()
                    .and_then(|items| items.iter().position(|i| i["pending"]["id"] == pending_id));
                let original = run["pending"].clone();
                run["pending"] = pending.clone();
                if let Some(result) = app
                    .actions
                    .preflight(app.store.records(), &mut run, &name, &args, &visibility)
                    .await
                    .context(failure::Step::ActionLedger)?
                {
                    return Ok(result);
                }
                pending = run["pending"].clone();
                if let Some(index) = batch_index {
                    run["batch"][index]["pending"] = pending.clone();
                    run["pending"] = original;
                }
                app.save(&mut run).await.context(failure::Step::RunRecord)?;
            }
            if crate::tools::retry_guard::needs_specific_approval(&pending)
                && pending["human_approved"] != true
            {
                return Ok(
                    json!({"status":"denied","output":"Additional matching action needs specific human authorization"}),
                );
            }
            // Command budget (C5): a run's and an account's `shell`/`python` commands share a
            // processor-time budget from the usage ledger and a count of commands going at once.
            let command_budget = if crate::usage_ledger::metered(&name) {
                let access = app
                    .chat
                    .live_access(
                        app.store.records(),
                        run["requester_user_id"]
                            .as_str()
                            .unwrap_or(app.store.current_user_id()),
                        &sid,
                        &agent_id,
                    )
                    .await
                    .context(failure::Step::CommandBudget)?;
                let pool = ScopedStorage::application_pool(app.store.records());
                if let Some(reason) = crate::usage_ledger::command_refusal(pool, &access, &run_id)
                    .await
                    .context(failure::Step::CommandBudget)?
                {
                    return Ok(json!({"status":"denied","output":reason}));
                }
                match crate::usage_ledger::CommandSlot::take(&access, &run_id) {
                    Ok(slot) => Some((access, slot)),
                    Err(reason) => return Ok(json!({"status":"denied","output":reason})),
                }
            } else {
                None
            };
            let claimed = app
                .actions
                .claim(app.store.records(), &run, &pending)
                .await
                .context(failure::Step::ActionLedger)?;
            if let Some(claimed) = &claimed {
                if claimed["claimed"] != true {
                    return Ok(A::response(&claimed["action"]));
                }
            }
            let result=async {
        // A session script holds no permit itself: each of its steps takes its own, and
        // holding an exclusive one here would block them. Nor does a call for the browser inside
        // the app or the person's own: it runs on the person's device and may wait minutes for them, and an exclusive
        // permit would hold up everybody's tools meanwhile.
        let _permit=if name=="script_run" || on_persons_device(&name,&pending) {None} else {
            Some(tool_execution::acquire_with_budget::<A>(&app.runtime_path,app.store.current_user_id(),&agent_id,&name,&settings,&cancel,total_budget).await.context(failure::Step::ExecutionSlot)?)
        };
        if config::Config::<C>::read(&app.runtime_path)?.tools.max_parallel_calls!=total_budget
            || tool_execution::resolve::<A>(&app.session_agent_abilities(&sid).await?,&sent_name)?!=settings
            || !match app.foreground_authorized(&sid,&run_id,&generation,&sent_name,&sent_args,&pending_id).await {
                Err(error) if crate::runtime::access_unreadable(&error)=>return Ok(json!({"status":"denied","output":ACCESS_UNREAD})),
                authorized=>authorized?,
            }
            || cancel.is_cancelled() || app.shutoff().await? {
            return Ok(json!({"status":"denied","output":"Authorization changed before execution; no operation dispatched"}));
        }
        let mut scoped=app.clone();
        scoped.store=scoped.store.for_agent(&agent_id).await.context(failure::Step::AgentAbilities)?;
        let clean=crate::runtime::actions::dispatched_arguments::<S,A>(&args);
        let execution_id=pending["action_pending_id"].as_str().unwrap_or(&pending_id).to_owned();
        #[cfg(any(test,feature="test-support"))] if name=="test_owner_purchase" {
            if let Some(claimed)=&claimed {return scoped.native.test_purchase(scoped.native_view(),&run,&claimed["action"],&clean).await;}
        }
        let started=std::time::Instant::now();
        scoped.session_operation(&sid,cancel.clone(),
            scoped.clone().call_raw(sid.clone(),run_id.clone(),generation.clone(),name.clone(),clean,execution_id,policy_version,cancel.clone())).await
            .map_err(|error| failure::boundary(error,failure::Stage::Execution,failure::Delivery::PossiblySent,started))
    }.await;
            if let Some((access, slot)) = command_budget {
                drop(slot);
                // The worker reports the command's processor time; a reply without it (a
                // refusal before it started) used none.
                let cpu_ms = result
                    .as_ref()
                    .ok()
                    .and_then(|reply| reply["cpu_seconds"].as_f64())
                    .filter(|seconds| seconds.is_finite() && *seconds > 0.0)
                    .map_or(0, |seconds| (seconds * 1000.0).round() as u64);
                if cpu_ms > 0 {
                    if let Err(error) = crate::usage_ledger::record_command(
                        ScopedStorage::application_pool(app.store.records()),
                        &access,
                        &run_id,
                        cpu_ms,
                    )
                    .await
                    {
                        tracing::warn!("Command time not counted: {error}");
                    }
                }
            }
            if let Some(claimed) = claimed {
                // A refusal proven to come before any effect settles as failed, not uncertain.
                let result = result.or_else(|error| match failure::no_effect(&error) {
                    Some(refused) => Ok(refused),
                    None => Err(error),
                });
                return app
                    .actions
                    .finish(app.store.records(), &run, &claimed["action"], &result)
                    .await;
            }
            result
        }
    }
    /// Whether the pending call may run now. An answer that cannot be read is no refusal
    /// (#605): it is read again a few times, without the lock in between, then returned as the
    /// error it is, and the call does not run.
    pub async fn foreground_authorized(
        &self,
        sid: &str,
        run_id: &str,
        generation: &str,
        name: &str,
        args: &Value,
        pending_id: &str,
    ) -> Result<bool> {
        let mut tries = 1;
        loop {
            let checked = self
                .foreground_check(sid, run_id, generation, name, args, pending_id)
                .await;
            match &checked {
                Err(error)
                    if tries < crate::runtime::UNREAD_ACCESS_TRIES
                        && crate::runtime::access_unreadable(error) =>
                {
                    tries += 1;
                    tokio::time::sleep(crate::runtime::UNREAD_ACCESS_WAIT).await;
                }
                _ => return checked,
            }
        }
    }
    async fn foreground_check(
        &self,
        sid: &str,
        run_id: &str,
        generation: &str,
        name: &str,
        args: &Value,
        pending_id: &str,
    ) -> Result<bool> {
        let app = self;
        let agent_id = app.session_agent_id(sid).await?;
        let _guard = app.step_hold(run_id).await;
        if !app.abilities.native_snapshot_current()? {
            return Ok(false);
        }
        let background = app
            .background_dispatch_authorized(sid, run_id, generation, pending_id, name, args)
            .await?;
        let authorized = match background {
            Some(authorized) => authorized,
            None => {
                // LONG-RUN S1: looked at only (chat, pending call, binding), so the
                // shared kept copy; the counter is read now as before.
                let run = app.run_fields(run_id).await?;
                if !app.chat.run_chat_exists(app.store.records(), &run).await? {
                    return Ok(false);
                }
                if let Some(pending) = crate::runtime::batch::pending_call(&run, pending_id) {
                    if !app
                        .native
                        .valid(app.store.records(), &run, &pending)
                        .await?
                        || (!pending["authorization"].is_null()
                            && pending["human_approved"] != true)
                    {
                        return Ok(false);
                    }
                    // Statement reduction S2 section 7: this check reads the caller's access
                    // once, after its other inputs, and hands that one read to the visibility,
                    // the tool decision and the model grant. It read the same caller, session and
                    // agent three times before (inside the controls, here, inside the grant).
                    // A hidden Chat designer run calls only the Designer's tools, whatever any
                    // access read says: a second wall beside the access's own narrowing.
                    // `designer_hidden` on a run is set only by message admission (prepare_message).
                    if run["designer_hidden"] == true
                        && !designer_tool(name, crate::tools::scout::judged_as(name, args))
                    {
                        tracing::warn!(tool = name, "hidden Chat designer run: tool refused");
                        return Ok(false);
                    }
                    let requester = run["requester_user_id"]
                        .as_str()
                        .unwrap_or(app.store.current_user_id());
                    let (mode_revision, mut visibility, state) =
                        app.ability_controls_parts(sid, requester).await?;
                    let mode = app.session_mode_for(sid, requester).await?;
                    let access = app
                        .chat
                        .live_access(app.store.records(), requester, sid, &agent_id)
                        .await?;
                    access.capability_level.decorate_visibility(&mut visibility);
                    let effective = app
                        .live_tool_decision(
                            &access,
                            crate::tools::scout::judged_as(name, args),
                            &visibility,
                            &state,
                            &run["loaded_abilities"],
                        )
                        .for_execution_mode(&mode)
                        .for_schedule_approval(
                            &mode,
                            crate::tools::scout::judged_as(name, args),
                            args,
                        );
                    let expected_args =
                        crate::tools::retry_guard::without_reserved(&pending["arguments"]);
                    let before_model = run["session_id"] == sid
                        && run["generation"] == generation
                        && run["status"] == "running"
                        && pending["state"] == "executing"
                        && expected_args == *args
                        && pending["mode_revision"] == json!(mode_revision)
                        && pending["visibility_revision"] == visibility["revision"]
                        && pending["ability_state_revision"] == state["revision"]
                        && pending["access_revision"] == json!(access.revision.clone())
                        && access.admitted();
                    // Evaluated exactly when the chain above would have reached it.
                    // The grant takes this check's access read; a different caller, session or
                    // agent in the run is still read live (`ContextView`).
                    let model_authorized = if before_model {
                        Some(app.run_model_grant_with(&run, &access).await?)
                    } else {
                        None
                    };
                    // Shadow (stream B4): compare with the step's revision answer; never decides.
                    let observed = crate::runtime::revision_shadow::Observed {
                        model_authorized,
                        mode_revision: Some(mode_revision),
                        access: Some(crate::runtime::revision_shadow::access_part(
                            &access,
                            mode_revision,
                            &visibility,
                            &state,
                            &mode,
                        )),
                    };
                    let baseline = crate::runtime::revision_shadow::baseline(run_id, generation);
                    app.shadow_check(
                        crate::runtime::revision_shadow::Kind::ToolCheck,
                        baseline.as_ref(),
                        &observed,
                    )
                    .await;
                    before_model
                        && model_authorized == Some(true)
                        && effective.permission != access::Permission::Off
                        && (effective.permission != access::Permission::Ask
                            || pending["human_approved"] == true)
                } else {
                    false
                }
            }
        };
        Ok(authorized)
    }
}

/// Whether a hidden Chat designer run may call `name` (judged as `judged`).
fn designer_tool(name: &str, judged: &str) -> bool {
    let listed = webagent_access::authority::DESIGNER_RUN_TOOLS;
    listed.contains(&name) && listed.contains(&judged)
}

#[cfg(test)]
mod designer_tests {
    use super::{designer_tool, on_persons_device};
    use serde_json::{json, Value};

    /// A hidden Chat designer run calls only the Designer's list, also when a call is judged as
    /// another tool.
    #[test]
    fn only_a_call_for_a_browser_of_the_person_takes_no_permit() {
        let free =
            |name: &str, browser: Value| on_persons_device(name, &json!({"browser":browser}));
        assert!(free("browser_read", json!("page")) && free("browser_input", json!("page")));
        assert!(free("browser_input", json!("own")));
        for browser in [Value::Null, json!("server"), json!("unknown")] {
            assert!(!free("browser_input", browser));
        }
        assert!(!free("shell", json!("page")));
    }

    #[test]
    fn a_hidden_designer_run_calls_only_its_list() {
        assert!(designer_tool("designer_propose", "designer_propose"));
        assert!(designer_tool("load_skill", "load_skill"));
        assert!(!designer_tool("file_write", "file_write"));
        assert!(!designer_tool("designer_propose", "file_write"));
        assert!(!designer_tool(
            "publish_main_message",
            "publish_main_message"
        ));
    }
}
