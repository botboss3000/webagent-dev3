//! Engine policy composition. Foreign owners supply current metadata, never cached decisions.
use super::ports::{
    AgentPolicy, ChatAuthority, NativePolicy, RunObservation, RunPresentation, ScopedStorage,
};
use super::{config, Runtime};
use crate::ports::{AdmissionEffects, ChatEffects, NotificationEffects, UsageEffects};
use crate::tools::failure::recheck_refused;
use anyhow::{anyhow, Result};
use serde_json::{json, Value};
use webagent_access::{self as access, authority::LiveAccess, chat_people};
impl<
        S: ScopedStorage
            + ChatEffects
            + AdmissionEffects
            + NotificationEffects
            + UsageEffects
            + RunObservation
            + RunPresentation,
        C: config::SchemaCatalog,
        B: crate::context::abilities::Catalog,
        A: super::actions::Actions<S>,
        H: ChatAuthority<S>,
        M,
        X: AgentPolicy<S> + NativePolicy,
    > Runtime<S, C, B, A, H, M, X>
{
    pub async fn session_agent_id(&self, sid: &str) -> Result<String> {
        self.chat.agent_id(self.store.records(), sid).await
    }
    pub async fn session_agent_abilities(&self, sid: &str) -> Result<Value> {
        let agent_id = self.session_agent_id(sid).await?;
        let scoped = self.store.for_agent(&agent_id).await?;
        let mut visibility = self.native.abilities(scoped.records(), &agent_id).await?;
        // The chat's browser choice, read with the rest so every decision sees the same one;
        // it counts only under the settings that let a chat change it, so it is read only then.
        if access::browser_choice::reads_chat_record(&visibility) {
            let mut chat = self
                .store
                .get(&format!("{}{sid}", access::browser_choice::CHAT_RECORD))
                .await?;
            // A run that moved to the server browser has it until it ends, and not while it is set
            // aside for the chat's next run, which may be another person's.
            if let Some(run) = chat.as_ref().and_then(access::browser_choice::away_run) {
                let run = self.store.run_fields(&format!("run:{run}")).await?;
                let over = |run: &Value| {
                    run["parked"] == true
                        || super::failure::terminal(run["status"].as_str().unwrap_or(""))
                };
                if run.is_none_or(|run| over(&run)) {
                    chat = None;
                }
            }
            access::browser_choice::decorate(&mut visibility, chat);
        }
        Ok(visibility)
    }
    /// Who this runtime acts for: the bound actor, else the chat's owner.
    fn caller(&self) -> &str {
        self.chat_actor
            .as_deref()
            .unwrap_or(self.store.current_user_id())
    }
    /// `person`'s own part of one of the chat's choice records (docs/shared-conversations.md);
    /// `None` when nothing was chosen.
    async fn own_choice(&self, record: &str, sid: &str, person: &str) -> Result<Option<Value>> {
        let record = self.store.get(&format!("{record}:{sid}")).await?;
        Ok(record.and_then(|record| {
            chat_people::choices_of(&record, self.store.current_user_id(), person)
        }))
    }
    /// The caller's ability choices in this chat.
    pub async fn session_ability_state(&self, sid: &str) -> Result<Value> {
        self.session_ability_state_for(sid, self.caller()).await
    }
    pub async fn session_ability_state_for(&self, sid: &str, person: &str) -> Result<Value> {
        let value = self
            .own_choice("session_ability_state", sid, person)
            .await?
            .unwrap_or_else(default_session_abilities);
        if value["revision"].as_u64().is_none()
            || !value["active"]
                .as_array()
                .is_some_and(|a| a.iter().all(Value::is_string))
            || !value["suppressed"]
                .as_array()
                .is_some_and(|a| a.iter().all(Value::is_string))
        {
            return Err(anyhow!("Invalid session ability state"));
        }
        Ok(value)
    }
    /// The caller's model choice in this chat; no entry and revision 0 when none was saved.
    pub async fn session_chat_controls(&self, sid: &str) -> Result<Value> {
        self.session_chat_controls_for(sid, self.caller()).await
    }
    pub async fn session_chat_controls_for(&self, sid: &str, person: &str) -> Result<Value> {
        Ok(self
            .own_choice("session_chat_controls", sid, person)
            .await?
            .unwrap_or_else(|| json!({"entry_id":null,"revision":0})))
    }
    /// The execution mode the caller's requests in this chat work in.
    pub async fn session_mode(&self, sid: &str) -> Result<Value> {
        self.session_mode_for(sid, self.caller()).await
    }
    /// The execution mode `person`'s requests in this chat work in. Someone who chose none works
    /// in the mode the agent gives a new chat. When `person` is not the owner, or anyone else is
    /// in the chat or wrote in it, the mode carries `shared` and Auto becomes Ask, with
    /// `chosen_mode` naming what was stored.
    pub async fn session_mode_for(&self, sid: &str, person: &str) -> Result<Value> {
        let chosen = self.own_choice("session_mode", sid, person).await?;
        // The kept copy `session_agent_id` reads; a failed read is an error, never "not shared".
        let session = self.chat.session(self.store.records(), sid).await?;
        let agent = session["agent_id"].as_str().unwrap_or("shared_default");
        let config = self.native.modes(self.store.records(), agent).await?;
        let own = person == self.store.current_user_id();
        let mut value = match chosen {
            Some(value) => value,
            None if own => default_session_mode(),
            None => {
                let mode = self
                    .native
                    .new_chat_mode(self.store.records(), agent, &config)
                    .await?;
                json!({"execution_mode":mode,"revision":0})
            }
        };
        if let Some(id) = value["execution_mode"].as_str() {
            // Removed custom modes fail closed to Ask.
            let entry = X::resolve_mode(&config, id).unwrap_or_else(|_| X::removed_mode());
            value["execution_mode"] = entry["id"].clone();
            value["definition"] = entry;
        }
        // Older records may still carry a "mode" field; it no longer has any meaning.
        if let Some(fields) = value.as_object_mut() {
            fields.remove("mode");
        }
        if value["revision"].as_u64().is_none() {
            return Err(anyhow!("Invalid session capability mode"));
        }
        if let Some(policy) = self
            .native
            .main_chat_schedule_approval(self.store.records(), agent, sid)
            .await?
        {
            value["schedule_approval"] = json!(policy);
        }
        if !own || chat_people::others_involved(&session) {
            if let Some(fields) = value.as_object_mut() {
                fields.remove("unattended");
            }
            value["shared"] = json!(true);
            if value["execution_mode"] == "auto" {
                let ask = X::resolve_mode(&config, "ask").unwrap_or_else(|_| X::removed_mode());
                value["chosen_mode"] = json!("auto");
                value["execution_mode"] = ask["id"].clone();
                value["definition"] = ask;
            }
        }
        Ok(value)
    }
    /// `person`'s mode revision with the check [`Self::session_mode_for`] applies to it. The
    /// agent's modes and the Main Chat schedule approval are not read: the revision does not
    /// depend on them (statement reduction S2 item 3). Callers that need the mode itself call
    /// `session_mode_for`, which reads them as before. `ability_controls_for` resolves the
    /// session's agent right after, so a session without one is still refused there.
    pub async fn session_mode_revision(&self, sid: &str, person: &str) -> Result<u64> {
        self.own_choice("session_mode", sid, person)
            .await?
            .unwrap_or_else(default_session_mode)["revision"]
            .as_u64()
            .ok_or_else(|| anyhow!("Invalid session capability mode"))
    }
    /// The visibility `ability_controls` returns, for a caller that reads only the agent's
    /// ability settings (tool result deduplication): the mode and the ability state are not
    /// read (statement reduction S2 item 6), nor the caller's access: these settings say nothing
    /// about it, and the checks before and after decide on it (#902).
    /// The capability decoration (`_capability_exposure`) is left out; no setting reads it.
    pub async fn ability_settings(&self, sid: &str) -> Result<Value> {
        self.session_agent_abilities(sid).await
    }
    pub async fn ability_controls(&self, sid: &str) -> Result<(u64, Value, Value)> {
        self.ability_controls_for(sid, self.caller()).await
    }
    /// `ability_controls_for` without its access read: the mode's revision, the agent's ability
    /// visibility (not yet decorated with the caller's capability level) and the ability state.
    /// For a check that reads the caller's access once itself and hands that one read to every
    /// consumer (statement reduction S2 section 7); the caller decorates the visibility with it
    /// (`access.capability_level.decorate_visibility`). The session's agent is resolved by the
    /// visibility read, so a session without one is refused here as before.
    pub async fn ability_controls_parts(
        &self,
        sid: &str,
        person: &str,
    ) -> Result<(u64, Value, Value)> {
        let mode_revision = self.session_mode_revision(sid, person).await?;
        let visibility = self.session_agent_abilities(sid).await?;
        let state = self.session_ability_state_for(sid, person).await?;
        Ok((mode_revision, visibility, state))
    }
    pub async fn ability_controls_for(
        &self,
        sid: &str,
        requester: &str,
    ) -> Result<(u64, Value, Value)> {
        let mode_revision = self.session_mode_revision(sid, requester).await?;
        let mut visibility = self.session_agent_abilities(sid).await?;
        let agent = self.session_agent_id(sid).await?;
        let access = self
            .chat
            .live_access(self.store.records(), requester, sid, &agent)
            .await?;
        access.capability_level.decorate_visibility(&mut visibility);
        let state = self.session_ability_state_for(sid, requester).await?;
        Ok((mode_revision, visibility, state))
    }
    /// An ability whose manifest names `config.required_model_role` stays off for an agent whose
    /// roster cannot resolve that role. Discovery applies it, so the model cannot load a tool it
    /// cannot run; the per-call path stays free of the model catalog read.
    pub async fn hide_without_model_role(
        &self,
        agent: &str,
        visibility: &mut Value,
        state: &Value,
    ) -> Result<()> {
        let required = self.abilities.required_model_roles(visibility, state);
        if required.is_empty() {
            return Ok(());
        }
        let roles: Vec<String> = required.iter().map(|(_, role)| role.clone()).collect();
        let scoped = self.store.for_agent(agent).await?;
        let unresolved = self
            .native
            .unresolved_model_roles(scoped.records(), agent, &roles)
            .await?;
        for (id, role) in required {
            if unresolved.contains(&role) {
                visibility["visibility"][id] = json!("off");
            }
        }
        Ok(())
    }
    /// Rechecks a native tool invocation against its persisted run and the caller's live policy
    /// immediately before it executes, then fences the run's database lease. Returns the run
    /// with `pending` set to the invocation being executed, which may come from a batch.
    pub async fn authorize_native(
        &self,
        sid: &str,
        rid: &str,
        generation: &str,
        pending_id: &str,
        name: &str,
        args: &Value,
        cancel: &tokio_util::sync::CancellationToken,
    ) -> Result<Value> {
        let mut run = self.run(rid).await?;
        let pending =
            crate::runtime::batch::dispatched_call(&run, pending_id).unwrap_or(Value::Null);
        // A stop is not a refusal: it keeps its interruption handling.
        if cancel.is_cancelled() || self.shutoff().await? {
            return Err(anyhow!("Core invocation is no longer authorized"));
        }
        if run["session_id"] != sid
            || run["status"] != "running"
            || run["generation"] != generation
            || pending["name"] != name
            || pending["state"] != "executing"
            || super::actions::dispatched_arguments::<S, A>(&pending["arguments"]) != *args
            || !self
                .chat
                .run_chat_exists(self.store.records(), &run)
                .await?
        {
            return Err(recheck_refused("Core invocation is no longer authorized"));
        }
        let agent = self.session_agent_id(sid).await?;
        if run["agent_id"].as_str().unwrap_or("shared_default") != agent {
            return Err(recheck_refused("Run agent changed"));
        }
        if !self
            .live_tool_allowed(sid, &agent, name, &run, &pending)
            .await?
        {
            return Err(recheck_refused(
                "Core tool access changed; obtain fresh authorization",
            ));
        }
        self.store
            .records()
            .native_fence(
                sid,
                rid,
                pending["id"].as_str().unwrap_or(pending_id),
                generation,
            )
            .await?;
        run["pending"] = pending;
        Ok(run)
    }
    /// A wrapper cannot use another ability's implementation to bypass its live tool denial.
    pub async fn authorize_dependency(&self, sid: &str, run: &Value, name: &str) -> Result<()> {
        let agent = self.session_agent_id(sid).await?;
        if !self
            .live_tool_allowed(sid, &agent, name, run, &run["pending"])
            .await?
        {
            return Err(anyhow!(
                "Required dependency tool is unavailable or needs fresh approval"
            ));
        }
        Ok(())
    }
    /// The live decision for `name` admits the caller now: denied tools fail, and tools that
    /// ask need the pending call's recorded human approval.
    async fn live_tool_allowed(
        &self,
        sid: &str,
        agent: &str,
        name: &str,
        run: &Value,
        pending: &Value,
    ) -> Result<bool> {
        // The choices of the person who asked for the run; the access of whoever acts now.
        let requester = run["requester_user_id"]
            .as_str()
            .unwrap_or(self.store.current_user_id());
        let (_, visibility, state) = self.ability_controls_for(sid, requester).await?;
        let mode = self.session_mode_for(sid, requester).await?;
        let access = self
            .chat
            .live_access(self.store.records(), self.caller(), sid, agent)
            .await?;
        // A call decided for one browser never runs in the other, nor while it is unknown: the
        // chat's browser must still be exactly the one it was decided for (a call without a
        // record is from before calls recorded one, which was the server browser).
        if access::browser_choice::own_name(name).is_some() {
            let now = access::browser_choice::effective(&visibility);
            if access::browser_choice::recorded(pending) != Some(now)
                || now == access::browser_choice::Browser::Unknown
            {
                return Ok(false);
            }
        }
        let decision = self
            .live_tool_decision(&access, name, &visibility, &state, &run["loaded_abilities"])
            .for_execution_mode(&mode)
            .for_schedule_approval(&mode, name, &pending["arguments"]);
        Ok(access.admitted()
            && decision.permission != access::Permission::Off
            && (decision.permission != access::Permission::Ask
                || pending["human_approved"] == true))
    }
    /// Saved approvals for a call the policy would ask about (`webagent_access::saved_approvals`).
    /// Records the "Remember this approval" offer on `pending` for the approval card and returns
    /// the saved approval that lets the call run without asking, if any. Only the chat owner's
    /// own runs offer or use them; never in Plan mode, for critical tools, the switch to Auto,
    /// agent messaging in a run an agent message started, another user's credential, or a run of
    /// an outside agent, and never while other people are in the chat (`mode["shared"]`). An
    /// automation's own approvals (`tools::automation_approval`) answer here too, for its critical
    /// tools, with the same exception for a shared chat. A
    /// repeat, separate-action or guard confirmation still asks, but may offer Remember.
    pub async fn saved_approval(
        &self,
        access: &LiveAccess,
        run: &Value,
        pending: &mut Value,
        mode: &Value,
        visibility: &Value,
        state: &Value,
    ) -> Result<Option<Value>> {
        use access::saved_approvals as saved;
        let name = pending["name"].as_str().unwrap_or("").to_owned();
        // A Browser Control call recorded its browser when it was decided (`browser_call`), so
        // its approval never runs in the other browser (`live_tool_allowed`).
        let browser = access::browser_choice::effective(visibility);
        let settings = access.saved_approvals;
        let owner = self.store.current_user_id();
        let critical =
            webagent_abilities::tool_definitions::get(&name).is_some_and(|tool| tool.critical);
        let messaging = H::messaging_owns(&name);
        let onward =
            run["received_agent_message"] == true || run["origin_agent_message"].is_object();
        let own = run["requester_user_id"]
            .as_str()
            .is_none_or(|requester| requester == owner)
            && pending["authorization"]["owner_user_id"]
                .as_str()
                .is_none_or(|credential_owner| credential_owner == owner);
        // A critical tool the person approved when they set up the automation this run is for.
        if own
            && mode["shared"] != true
            && mode["execution_mode"] != "plan"
            && !crate::tools::retry_guard::needs_specific_approval(pending)
        {
            use crate::tools::{automation_approval, scout};
            let judged = scout::judged_as(&name, &pending["arguments"]);
            if let Some(found) = automation_approval::covering(run, judged, &pending["arguments"]) {
                return Ok(Some(automation_approval::entry(run, found)));
            }
        }
        // What an outside agent asks for is decided each time (docs/outside-agents.md).
        if !settings.enabled
            || !run["outside"].is_null()
            || mode["execution_mode"] == "plan"
            // Other people are in the chat, or this is their run: the owner decides each time.
            || mode["shared"] == true
            || !saved::rememberable_call(&name, critical, messaging, onward)
            || !own
        {
            return Ok(None);
        }
        let abilities =
            self.abilities
                .tool_abilities(&name, visibility, state, &run["loaded_abilities"]);
        // None is saved or used while the chat's browser is unknown, and an approval for one
        // browser never matches a call in the other (`saved_approvals::browser_of`).
        let Some(kept_as) = access::browser_choice::approval_name(&name, browser) else {
            return Ok(None);
        };
        let fingerprint = access.tool_permission_fingerprint(&kept_as, &abilities);
        // A messaging approval fixes the destination and delivery; the words stay free.
        let free: &[&str] = if messaging { &saved::MESSAGE_ARGS } else { &[] };
        // The browser the approval is for: the server's is not recorded (older entries and every
        // other tool are server entries).
        let browser = (kept_as != name).then(|| access::browser_choice::label(browser));
        pending["remember"] = json!({"agent_wide":settings.agent_wide,"fingerprint":fingerprint,
            "free":free,"browser":browser});
        if crate::tools::retry_guard::needs_specific_approval(pending) {
            return Ok(None);
        }
        let agent = run["agent_id"].as_str().unwrap_or("shared_default");
        let Some(doc) = self.store.get(&saved::key(agent)).await? else {
            return Ok(None);
        };
        let call = saved::Call {
            tool: &name,
            args: &pending["arguments"],
            session_id: run["session_id"].as_str().unwrap_or(""),
            owner,
            fingerprint: &fingerprint,
            browser,
            settings,
        };
        Ok(saved::find(&doc, &call).cloned())
    }
    pub fn live_tool_decision(
        &self,
        access: &LiveAccess,
        name: &str,
        visibility: &Value,
        state: &Value,
        loaded: &Value,
    ) -> access::ToolDecision {
        let (available, visible) = self.abilities.tool_gate(name, visibility, state, loaded);
        let abilities = self
            .abilities
            .tool_abilities(name, visibility, state, loaded);
        let gate = webagent_abilities::ToolGate {
            installed: available,
            available,
            visible,
            abilities,
        };
        self.live_tool_decision_gated(access, name, visibility, &gate)
    }
    /// `live_tool_decision` with the tool's gate already worked out by `Catalog::tool_gates`
    /// for the whole call.
    pub fn live_tool_decision_gated(
        &self,
        access: &LiveAccess,
        name: &str,
        visibility: &Value,
        gate: &webagent_abilities::ToolGate,
    ) -> access::ToolDecision {
        let browser = access::browser_choice::effective(visibility);
        self.tool_decision_for_browser(access, name, visibility, gate, browser)
    }
    /// `live_tool_decision_gated` for a tool list: the browser comes from the setting alone
    /// (`browser_choice::listing`), so the offered tools do not change during a chat.
    pub fn live_tool_listing_gated(
        &self,
        access: &LiveAccess,
        name: &str,
        visibility: &Value,
        gate: &webagent_abilities::ToolGate,
    ) -> access::ToolDecision {
        let browser = access::browser_choice::listing(visibility);
        self.tool_decision_for_browser(access, name, visibility, gate, browser)
    }
    fn tool_decision_for_browser(
        &self,
        access: &LiveAccess,
        name: &str,
        visibility: &Value,
        gate: &webagent_abilities::ToolGate,
        browser: access::browser_choice::Browser,
    ) -> access::ToolDecision {
        // Administrator tools serve only Administrator-role accounts, whatever the agent,
        // tier or level grants.
        if self.abilities.administrator_tool(name) && !access.principal.administrator() {
            return access::ToolDecision {
                permission: access::Permission::Off,
                reason: access::Reason::CallerDenied,
            };
        }
        // Core tools (`core: true` in `<tool>.tool.json`) skip ability and tier gating.
        if webagent_abilities::tool_definitions::is_core(name) {
            return access.tool_decision(name, true, true);
        }
        let (available, visible, ability_ids) = (gate.available, gate.visible, &gate.abilities);
        let mut decision =
            access.tool_decision_for_abilities(name, ability_ids, available, visible);
        // A Browser Control call is decided for the browser the chat uses: the own browser by
        // its own permission when the owner set one, else never looser than the server's.
        let own_set = (browser != access::browser_choice::Browser::Server)
            .then(|| access.own_browser_decision(name, ability_ids, available, visible))
            .flatten();
        let permission =
            access::browser_choice::decide(name, browser, decision.permission, own_set);
        if permission != decision.permission {
            decision = access::ToolDecision {
                permission,
                reason: match permission {
                    access::Permission::Off => access::Reason::Unavailable,
                    access::Permission::Ask => access::Reason::ApprovalRequired,
                    access::Permission::Auto => access::Reason::Allowed,
                },
            };
        }
        // A tool switched off for this agent is denied as if it did not exist, so no
        // denial reason confirms a hidden capability. Only the reason changes.
        if decision.permission == access::Permission::Off
            && self.abilities.tool_off(name, visibility)
        {
            return access::ToolDecision {
                permission: access::Permission::Off,
                reason: access::Reason::Unavailable,
            };
        }
        decision
    }
    /// The live decision for a person calling `name` directly (not the model): ability
    /// visibility and loading do not apply; the caller, tier, role and level layers do.
    pub fn direct_tool_decision(&self, access: &LiveAccess, name: &str) -> access::ToolDecision {
        if self.abilities.administrator_tool(name) && !access.principal.administrator() {
            return access::ToolDecision {
                permission: access::Permission::Off,
                reason: access::Reason::CallerDenied,
            };
        }
        access.tool_decision(name, true, true)
    }
    pub fn filter_ability_entry(
        &self,
        access: &LiveAccess,
        entry: &mut Value,
        visibility: &Value,
        state: &Value,
        loaded: &Value,
    ) -> bool {
        let id = entry["id"].as_str().unwrap_or("");
        if !access.ability_offered(id) {
            return false;
        }
        let Some(tools) = entry["tools"].as_array_mut() else {
            return false;
        };
        tools.retain(|tool| {
            let name = tool["name"].as_str().unwrap_or("");
            if self.abilities.administrator_tool(name) && !access.principal.administrator() {
                return false;
            }
            let (available, _) = self.abilities.tool_gate(name, visibility, state, loaded);
            let ability_ids = self
                .abilities
                .tool_abilities(name, visibility, state, loaded);
            let decision = access.tool_decision_for_abilities(name, &ability_ids, available, true);
            let own_set = access.own_browser_decision(name, &ability_ids, available, true);
            listed_for_browser(name, visibility, decision, own_set)
        });
        !tools.is_empty()
    }

    /// `filter_ability_entry` with every tool's gate already worked out by
    /// `Catalog::tool_gates` for the whole call.
    pub fn filter_ability_entry_gated(
        &self,
        access: &LiveAccess,
        entry: &mut Value,
        visibility: &Value,
        gates: &std::collections::BTreeMap<String, webagent_abilities::ToolGate>,
    ) -> bool {
        let id = entry["id"].as_str().unwrap_or("");
        if !access.ability_offered(id) {
            return false;
        }
        let Some(tools) = entry["tools"].as_array_mut() else {
            return false;
        };
        tools.retain(|tool| {
            let name = tool["name"].as_str().unwrap_or("");
            if self.abilities.administrator_tool(name) && !access.principal.administrator() {
                return false;
            }
            let gate = gates.get(name).cloned().unwrap_or_default();
            let decision =
                access.tool_decision_for_abilities(name, &gate.abilities, gate.available, true);
            let own_set = access.own_browser_decision(name, &gate.abilities, gate.available, true);
            listed_for_browser(name, visibility, decision, own_set)
        });
        !tools.is_empty()
    }

    pub async fn action_statuses(&self, run: &Value) -> Result<Vec<Value>> {
        let ledger = self.actions.ledger(self.store.records(), run).await?;
        let agent = run["agent_id"].as_str().unwrap_or("shared_default");
        let sid = run["session_id"]
            .as_str()
            .ok_or_else(|| anyhow!("Missing action session"))?;
        let requester = run["requester_user_id"]
            .as_str()
            .unwrap_or(self.store.current_user_id());
        let (_, visibility, state) = self.ability_controls_for(sid, requester).await?;
        let access = self
            .chat
            .live_access(self.store.records(), ledger.current_user_id(), sid, agent)
            .await?;
        let mut records = Vec::new();
        for action in self.actions.list_for_agent(&ledger, agent).await? {
            let name = action["tool"].as_str().unwrap_or("");
            if access.admitted()
                && self
                    .live_tool_decision(
                        &access,
                        name,
                        &visibility,
                        &state,
                        &run["loaded_abilities"],
                    )
                    .permission
                    != access::Permission::Off
            {
                records.push(A::summary(&action));
            }
        }
        Ok(records)
    }
}
pub fn default_session_mode() -> Value {
    json!({"revision":0})
}
pub fn default_session_abilities() -> Value {
    json!({"revision":0,"active":[],"suppressed":[]})
}

/// Mark `pending` approved by `entry` (a saved approval) and queue its activity row, an
/// `approval:` step that session context assembly skips.
pub fn approve_by_saved(run: &mut Value, pending: &mut Value, entry: &Value) {
    pending["decision"] = json!("approve");
    pending["saved_approval"] = entry["id"].clone();
    let row = json!({"step":format!("approval:{}", pending["id"].as_str().unwrap_or("")),
        "item":{"type":"saved_approval","tool":pending["name"],"reach":entry["reach"],
            "match":entry["match"]}});
    match run["_activity_items"].as_array_mut() {
        Some(items) => items.push(row),
        None => run["_activity_items"] = json!([row]),
    }
    count_tool_use(run, pending["name"].as_str().unwrap_or(""), "saved");
}

/// Count an approval the run asked for (`asked`), a saved approval it used (`saved`) or a
/// repeat-guard event (`repeat_*`, from `tools::retry_guard`) for `tool`. The run's first
/// terminal save adds these, with its tool calls, to the owner's tool-use counters
/// (`Repository::save_run`; columns in `webagent_storage::tool_use::TOOL_USE_COUNTERS`).
pub fn count_tool_use(run: &mut Value, tool: &str, field: &str) {
    if tool.is_empty() {
        return;
    }
    let slot = &mut run["_tool_use"][tool][field];
    *slot = json!(slot.as_u64().unwrap_or(0) + 1);
}

/// Whether `run` is the person's own chat run: not an automation or webhook
/// (`module_binding`), an outside agent's, or one an agent message started.
pub fn attended(run: &Value) -> bool {
    run["outside"].is_null()
        && !run["module_binding"].is_object()
        && run["received_agent_message"] != true
        && !run["origin_agent_message"].is_object()
}

/// The browser step of every Browser Control call when it is decided, Auto ones too: records on
/// `pending` the browser it is decided for (`browser_choice::record`; the action runs only
/// there) and returns why it must not run at all, with nothing done
/// (`browser_choice::call_refusal`). `None` for every other tool.
pub fn browser_call(
    access: &LiveAccess,
    attended: bool,
    name: &str,
    pending: &mut Value,
    visibility: &Value,
    permission: access::Permission,
) -> Option<String> {
    use access::browser_choice as choice;
    let caller = choice::Caller {
        signed_in: access.principal.role != access::Role::Guest
            && access.principal.tier_id != access::ANONYMOUS_TIER,
        attended,
    };
    if name == choice::STATUS_TOOL {
        return choice::status_refusal(caller).map(Into::into);
    }
    choice::own_name(name)?;
    let browser = choice::effective(visibility);
    if let Err(why) = choice::record(name, pending, browser) {
        return Some(why.into());
    }
    choice::call_refusal(
        name,
        browser,
        choice::reads_chat_record(visibility),
        permission,
        caller,
    )
}

/// Whether a listed tool stays in an ability entry: offered, and for a Browser Control tool
/// not off for the browser the list is offered for (`browser_choice::listing`). On the own
/// browser an own permission the owner set (`own_set`) decides by itself.
fn listed_for_browser(
    name: &str,
    visibility: &Value,
    decision: access::ToolDecision,
    own_set: Option<access::Permission>,
) -> bool {
    use access::browser_choice::{decide, listing, Browser};
    let browser = listing(visibility);
    if browser == Browser::Own && own_set.is_some() {
        return decide(name, browser, decision.permission, own_set) != access::Permission::Off;
    }
    let own_set = own_set.filter(|_| browser != Browser::Server);
    decision.offered()
        && decide(name, browser, decision.permission, own_set) != access::Permission::Off
}
