//! Engine current-owner authority and source composition, over Context-owned materialization.
use crate::context::abilities::Catalog;
use crate::ports::*;
use crate::runtime::{config, models::ModelRecords, ports::*, Runtime};
use crate::{context_assembly, context_input, provider};
use anyhow::{bail, Result};
use serde_json::{json, Value};
use tokio_util::sync::CancellationToken;
use webagent_assets_contracts::State;
use webagent_capability_contracts::{Guidance, PreparedCapability};
use webagent_provider_contracts::ProfileV1;

pub use webagent_context::assets::{record_tool_operation, Working};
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
            + SkillSources<S>
            + PromptSlots<S>
            + MainGuidance<S>
            + crate::runtime::native::NativeDispatch<S, C, B, H::Binding>,
    > Runtime<S, C, B, A, H, M, X>
{
    pub fn asset_catalog(&self) -> Result<B> {
        self.abilities.current()
    }
    pub fn source_fence(&self) -> Result<String> {
        let app = self;
        let fresh = app.asset_catalog()?;
        // LOOP-CPU fix 4 (i): each live version is computed once in this call (it was four times)
        // and used only here; nothing is kept for the next call. Everything else stays fresh.
        let (held_live, fresh_live) = (app.abilities.live_version(), fresh.live_version());
        if source_changed(
            app.abilities.version(),
            fresh.version(),
            &held_live,
            &fresh_live,
        ) {
            bail!("Context assets source changed");
        }
        let base = provider::Provider::instructions_for_snapshot(
            provider::DEFAULT_INSTRUCTIONS,
            crate::ports::AgentMetadata::root(app.store.records()),
            fresh.source_root(),
        )?;
        let engines = crate::components::catalog()?;
        let controls =
            crate::components::controls(crate::ports::AgentMetadata::root(app.store.records()))?;
        Ok(fence_digest(
            app.abilities.version(),
            &held_live,
            fresh.version(),
            &fresh_live,
            &base,
            &engines.revision,
            &controls,
        ))
    }
    fn asset_identity(&self, run: &Value) -> Result<(String, String, String)> {
        webagent_context::assets::identity(run, self.store.current_user_id())
    }
    async fn asset_legacy_seed(&self, run: &mut Value, state: &State) -> Result<bool> {
        if !webagent_context::assets::legacy_seed_needed(run, state) {
            return Ok(false);
        }
        let (_sid, _agent, _requester) = self.asset_identity(run)?;
        let rid = run["id"]
            .as_str()
            .ok_or_else(|| anyhow::anyhow!("Context assets run missing"))?
            .to_owned();
        let canonical = self.run(&rid).await?;
        let operation = webagent_context::assets::legacy_operation(
            run,
            &canonical,
            self.store.current_user_id(),
        )?;
        run["_context_assets_operation"] = json!(operation);
        self.save(run).await?;
        Ok(true)
    }
    pub async fn hydrate_context(&self, run: &mut Value) -> Result<State> {
        let app = self;
        let (sid, agent, requester) = app.asset_identity(run)?;
        let scoped = app.store.for_agent(&agent).await?;
        let mut state = scoped.context_assets(&sid, &agent, &requester).await?;
        if app.asset_legacy_seed(run, &state).await? {
            state = scoped.context_assets(&sid, &agent, &requester).await?;
        }
        let changed = webagent_context::assets::hydrate_selectors(run, &state, X::tool_marker)?;
        if changed {
            app.save(run).await?;
        }
        Ok(state)
    }
    pub async fn context_fingerprint(
        &self,
        sid: &str,
        agent_id: &str,
        loaded: &Value,
        selected: &Value,
        skills: &Value,
        optimization: &Value,
        requester: &str,
        context: Option<&crate::runtime::call_context::CallContext>,
    ) -> Result<String> {
        Ok(self
            .context_fingerprint_parts(
                sid,
                agent_id,
                loaded,
                selected,
                skills,
                optimization,
                requester,
                context,
            )
            .await?
            .0)
    }
    /// The context key and, beside it, the access part the revision shadow compares
    /// (`revision_shadow::access_part` of the same reads).
    pub async fn context_fingerprint_parts(
        &self,
        sid: &str,
        agent_id: &str,
        loaded: &Value,
        selected: &Value,
        skills: &Value,
        optimization: &Value,
        requester: &str,
        context: Option<&crate::runtime::call_context::CallContext>,
    ) -> Result<(String, String)> {
        let app = self;
        // With the step's `CallContext` (context preparation) the step's own catalog and access
        // reads stand; without one (the dispatch fence, native tools) everything is read fresh.
        let owned;
        let fresh = match context {
            Some(_) => app.abilities.as_ref(),
            None => {
                owned = app.asset_catalog()?;
                &owned
            }
        };
        // Statement reduction S2 section 7: read fresh (no `CallContext`: the dispatch fence,
        // native tools), the caller's access is read once, after the controls, when it is the
        // one `ability_controls_for` would read (the session's agent); before, twice.
        let (access, (mode_revision, visibility, state)) = match context {
            None if app.session_agent_id(sid).await? == agent_id => {
                let (mode_revision, mut visibility, state) =
                    app.ability_controls_parts(sid).await?;
                let access = app
                    .chat
                    .live_access(app.store.records(), requester, sid, agent_id)
                    .await?;
                access.capability_level.decorate_visibility(&mut visibility);
                (access, (mode_revision, visibility, state))
            }
            _ => (
                app.live_access_in(requester, sid, agent_id, context)
                    .await?,
                app.ability_controls_in(sid, requester, context).await?,
            ),
        };
        let mode = app.session_mode_in(sid, context).await?;
        let scoped = app.store.for_agent(agent_id).await?;
        let ledger = scoped.context_assets(sid, agent_id, requester).await?;
        let own = app
            .native
            .own_skills(scoped.for_user(requester).await?.records())
            .await?;
        let base = provider::Provider::instructions_for_snapshot(
            provider::DEFAULT_INSTRUCTIONS,
            crate::ports::AgentMetadata::root(app.store.records()),
            fresh.source_root(),
        )?;
        let slots = app.native.prompt_slots(scoped.records(), agent_id).await?;
        let main_chat =
            Box::pin(app.native.main_guidance(app.store.records(), agent_id, sid)).await?;
        let engines = crate::components::catalog()?;
        let controls =
            crate::components::controls(crate::ports::AgentMetadata::root(app.store.records()))?;
        let access_part = crate::runtime::revision_shadow::access_part(
            &access,
            mode_revision,
            &visibility,
            &state,
            &mode,
        );
        let key = crate::digest(&json!([
            fresh.version(),
            fresh.live_version(),
            mode_revision,
            visibility,
            state,
            mode,
            loaded,
            selected,
            skills,
            optimization,
            access.context_fingerprint(),
            ledger.selectors,
            own["revision"],
            own,
            base,
            slots,
            main_chat,
            engines.revision,
            controls
        ]));
        Ok((key, access_part))
    }
    pub async fn prepare_capability(
        &self,
        run: &Value,
        schemas: &[Value],
        guidance: Vec<Guidance>,
        menu: String,
        sourcefingerprint: &str,
        cancel: &CancellationToken,
    ) -> Result<PreparedCapability> {
        let app = self;
        let (sid, agent, requester) = app.asset_identity(run)?;
        let scoped = app.store.for_agent(&agent).await?;
        let _fresh = app.asset_catalog()?;
        let slots = app.native.prompt_slots(scoped.records(), &agent).await?;
        let live_slots = context_assembly::pinned_instructions("", &slots)?;
        // There is no base prompt: instructions are the agent's prompt slots and skills.
        // The Main Notes guidance leads the Main Notes section instead.
        let base_prompt = String::new();
        let ledger = scoped.context_assets(&sid, &agent, &requester).await?;
        let request = webagent_context::assets::capability_request(
            base_prompt,
            live_slots,
            ledger,
            schemas,
            guidance,
            menu,
            sourcefingerprint,
        )?;
        crate::components::capability_prepare(
            crate::ports::AgentMetadata::root(app.store.records()),
            &request,
            cancel,
        )
        .await
    }
    pub async fn project_context(
        &self,
        run: &mut Value,
        cap: &PreparedCapability,
        profile: &ProfileV1,
        schemas: &[Value],
        history: &[Value],
        contributions: &[context_input::Contribution],
        call: context_input::CallIdentity,
        cancel: &CancellationToken,
    ) -> Result<Working> {
        let (sid, agent, requester) = self.asset_identity(run)?;
        let scoped = self.store.for_agent(&agent).await?;
        let ledger = scoped.context_assets(&sid, &agent, &requester).await?;
        let session = scoped
            .get(&format!("session:{sid}"))
            .await?
            .ok_or_else(|| anyhow::anyhow!("Context session missing"))?;
        let basis = webagent_context::assets::notes_basis(&session);
        let (mut notes, updates) = Box::pin(self.native.main_notes(
            self.store.records(),
            &agent,
            &sid,
            &requester,
            &basis,
        ))
        .await?;
        // The session task list follows the notes, pinned at the same basis; its one-line
        // state joins this step's guidance message only.
        // Task Progress off on the Abilities page leaves the task list out.
        let (tasks, task_lines, task_updates) = if run["task_off"] == true {
            Default::default()
        } else {
            Box::pin(
                self.native
                    .session_tasks(self.store.records(), &sid, &basis),
            )
            .await?
        };
        notes.extend(tasks);
        let mut contributions = contributions.to_vec();
        // A turn-end nudge (the reply would have ended the turn with task work left) joins
        // the end of this call's history as a task_list_read row, so it shows in the activity
        // group (docs/task-progress.md).
        let nudge = run["task_nudge"].as_str().map(str::to_owned);
        for (index, content) in task_lines.into_iter().enumerate() {
            contributions.push(context_input::Contribution {
                id: format!("session_tasks_{index}"),
                source: "native_session_tasks".into(),
                lifetime: context_input::Lifetime::Call,
                content,
                turn: call.turn,
                call: call.call,
            });
        }
        // Improvement Reports (docs/improvement-reports.md): reports opened since the last call
        // and every unsettled report's step join this call's guidance only.
        let improvement =
            webagent_improvement_reports::Settings::from_value(&run["improvement_settings"]);
        if improvement.enabled {
            let opened = std::mem::take(&mut run["improvement_opened"]);
            let state: webagent_improvement_reports::Reports = scoped
                .get(&webagent_improvement_reports::key(&sid))
                .await?
                .and_then(|value| serde_json::from_value(value).ok())
                .unwrap_or_default();
            let steps = webagent_improvement_reports::steps(
                &state,
                &improvement,
                run["improvement_compacting"] == true,
            );
            let content = opened
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|line| line.as_str().map(str::to_owned))
                .chain(steps)
                .collect::<Vec<_>>()
                .join("\n");
            if !content.is_empty() {
                contributions.push(context_input::Contribution {
                    id: "improvement_reports".into(),
                    source: "native_improvement_reports".into(),
                    lifetime: context_input::Lifetime::Call,
                    content,
                    turn: call.turn,
                    call: call.call,
                });
            }
        }
        // Another session's Main Notes changes join the history as tool-call rows, once each,
        // where they stay (and stay cached); a fold keeps them after its block.
        let mut rows = Vec::new();
        // Each update reads as a main_notes_read of the changes since the version before it.
        for (version, text) in updates {
            let id = format!("main_notes_read-{}", uuid::Uuid::new_v4());
            let arguments =
                json!({"since_version":version.saturating_sub(1),"changed_by":"another session"});
            rows.push(
                json!({"type":"function_call","call_id":id,"name":"main_notes_read",
                "arguments":arguments.to_string()}),
            );
            rows.push(json!({"type":"function_call_output","call_id":id,"output":text}));
        }
        // The user's task list edits join the history the same way, once each.
        for (revision, text) in task_updates {
            let id = format!("task_list_read-{}", uuid::Uuid::new_v4());
            let arguments = json!({"revision":revision,"changed_by":"the user"});
            rows.push(
                json!({"type":"function_call","call_id":id,"name":"task_list_read",
                "arguments":arguments.to_string()}),
            );
            rows.push(json!({"type":"function_call_output","call_id":id,"output":text}));
        }
        // The history always shows the current execution mode: at the start, after the user
        // changes it, and after compaction the server adds a set_execution_mode result, unless
        // the latest one in the history (the agent's own call included) already shows it.
        let mode = self.session_mode(&sid).await?;
        let revision = mode["revision"].as_u64().unwrap_or(0);
        let shown = latest_mode_revision(history);
        if shown != Some(revision) {
            let id = mode["definition"]["id"].as_str().unwrap_or("ask");
            let (changed_by, reason) = match shown {
                Some(_) => (
                    "user",
                    "The user changed the execution mode; you did not call this.",
                ),
                None if revision == 0 => {
                    ("session_start", "The session's starting execution mode.")
                }
                None => ("session", "The session's current execution mode."),
            };
            let mut output =
                json!({"status":"success","mode":id,"revision":revision,"reason":reason});
            if webagent_context::defaults::mode_guidance() != "per_step" {
                output["guidance"] = json!(format!(
                    "Execution mode: {}\n{}",
                    mode["definition"]["label"].as_str().unwrap_or(id),
                    mode["definition"]["prompt"].as_str().unwrap_or("").trim()
                ));
            }
            let call_id = format!("set_execution_mode-{}", uuid::Uuid::new_v4());
            rows.push(
                json!({"type":"function_call","call_id":call_id,"name":"set_execution_mode",
                "arguments":json!({"mode":id,"changed_by":changed_by}).to_string()}),
            );
            rows.push(json!({"type":"function_call_output","call_id":call_id,"output":output.to_string()}));
        }
        // A turn-end nudge comes last, for the one call that answers it.
        if let Some(text) = nudge {
            let id = format!("task_list_read-{}", uuid::Uuid::new_v4());
            let arguments = json!({"changed_by":"the turn-end check"});
            rows.push(
                json!({"type":"function_call","call_id":id,"name":"task_list_read",
                "arguments":arguments.to_string()}),
            );
            rows.push(json!({"type":"function_call_output","call_id":id,"output":text}));
        }
        let mut extended;
        let history = if rows.is_empty() {
            history
        } else {
            extended = history.to_vec();
            if let Some(input) = run["input"].as_array_mut() {
                input.extend(rows.iter().cloned());
            }
            extended.extend(rows.iter().cloned());
            // Journal them so later runs of this session rebuild them from its history.
            self.store
                .save_run_observed(run, "history_rows", &json!({"items":rows}))
                .await?;
            extended.as_slice()
        };
        // The size report measured the history before these entries; count them as projection
        // growth (each array item plus its separating comma).
        let added: usize = rows
            .iter()
            .map(|row| serde_json::to_vec(row).map_or(0, |bytes| bytes.len() + 1))
            .sum();
        let mut projected = webagent_context::assets::project_context(
            run,
            cap,
            profile,
            schemas,
            history,
            &contributions,
            &notes,
            call,
            ledger,
            &session,
            &agent,
            &requester,
            crate::ports::AgentMetadata::root(self.store.records()),
            &crate::context::bridge::Planner,
            cancel,
        )
        .await?;
        projected.extra_json_bytes += added;
        Ok(projected)
    }
}

/// The mode revision in the latest successful set_execution_mode result in `history`.
fn latest_mode_revision(history: &[Value]) -> Option<u64> {
    let calls: std::collections::HashSet<&str> = history
        .iter()
        .filter(|item| item["type"] == "function_call" && item["name"] == "set_execution_mode")
        .filter_map(|item| item["call_id"].as_str())
        .collect();
    history.iter().rev().find_map(|item| {
        if item["type"] != "function_call_output"
            || !item["call_id"]
                .as_str()
                .is_some_and(|id| calls.contains(id))
        {
            return None;
        }
        let output: Value = serde_json::from_str(item["output"].as_str()?).ok()?;
        if output["status"] != "success" {
            return None;
        }
        output["revision"]
            .as_u64()
            .or_else(|| output["output"]["revision"].as_u64())
    })
}

/// Whether the step's catalog (held) and the current one (fresh) differ: another release, or a
/// changed live skill or tool body.
fn source_changed(
    held_version: &str,
    fresh_version: &str,
    held_live: &str,
    fresh_live: &str,
) -> bool {
    fresh_version != held_version || fresh_live != held_live
}

/// The source fence key, in the order and shape it has always had.
fn fence_digest(
    held_version: &str,
    held_live: &str,
    fresh_version: &str,
    fresh_live: &str,
    base: &impl serde::Serialize,
    engines_revision: &str,
    controls: &impl serde::Serialize,
) -> String {
    crate::digest(&json!([
        held_version,
        held_live,
        fresh_version,
        fresh_live,
        base,
        engines_revision,
        controls
    ]))
}

#[cfg(test)]
mod fence_tests {
    use super::*;

    /// The fence before fix 4 (i): the reference.
    fn old_fence(
        held: (&str, &dyn Fn() -> String),
        fresh: (&str, &dyn Fn() -> String),
        base: &Value,
        engines_revision: &str,
        controls: &Value,
    ) -> Option<String> {
        if fresh.0 != held.0 || fresh.1() != held.1() {
            return None;
        }
        Some(crate::digest(&json!([
            held.0,
            held.1(),
            fresh.0,
            fresh.1(),
            base.clone(),
            engines_revision,
            controls.clone()
        ])))
    }

    fn new_fence(
        held: (&str, &dyn Fn() -> String),
        fresh: (&str, &dyn Fn() -> String),
        base: &Value,
        engines_revision: &str,
        controls: &Value,
    ) -> Option<String> {
        let (held_live, fresh_live) = (held.1(), fresh.1());
        if source_changed(held.0, fresh.0, &held_live, &fresh_live) {
            return None;
        }
        Some(fence_digest(
            held.0,
            &held_live,
            fresh.0,
            &fresh_live,
            base,
            engines_revision,
            controls,
        ))
    }

    /// LOOP-CPU fix 4 (i): the fence answers exactly as before for an unchanged source, a skill
    /// changed between step top and dispatch, and a release switch; each live version is
    /// computed once per call instead of up to twice per side.
    #[test]
    fn the_fence_is_unchanged_with_each_live_version_computed_once() {
        let base = json!("base instructions");
        let controls = json!({"revision": 3});
        fn counting<'a>(
            calls: &'a std::cell::Cell<u32>,
            text: &'static str,
        ) -> impl Fn() -> String + 'a {
            move || {
                calls.set(calls.get() + 1);
                text.to_owned()
            }
        }
        let calls = std::cell::Cell::new(0);
        let (same_a, same_b) = (counting(&calls, "skills-1"), counting(&calls, "skills-1"));
        let (old_a, old_b) = (counting(&calls, "skills-1"), counting(&calls, "skills-1"));
        // Unchanged source: the same key as before.
        let new_key = new_fence(("r1", &same_a), ("r1", &same_b), &base, "e1", &controls);
        let new_calls = calls.replace(0);
        let old_key = old_fence(("r1", &old_a), ("r1", &old_b), &base, "e1", &controls);
        let old_calls = calls.replace(0);
        assert!(new_key.is_some());
        assert_eq!(new_key, old_key);
        assert_eq!((new_calls, old_calls), (2, 4));
        // A different engine revision or controls still changes the key.
        assert_ne!(
            new_fence(("r1", &same_a), ("r1", &same_b), &base, "e2", &controls),
            old_key
        );
        // A skill changed between step top and dispatch: refused, as before.
        let changed = counting(&calls, "skills-2");
        assert_eq!(
            new_fence(("r1", &same_a), ("r1", &changed), &base, "e1", &controls),
            None
        );
        assert_eq!(
            old_fence(("r1", &same_a), ("r1", &changed), &base, "e1", &controls),
            None
        );
        // A release switch: refused, as before.
        assert_eq!(
            new_fence(("r1", &same_a), ("r2", &same_b), &base, "e1", &controls),
            None
        );
        assert_eq!(
            old_fence(("r1", &same_a), ("r2", &same_b), &base, "e1", &controls),
            None
        );
    }
}
