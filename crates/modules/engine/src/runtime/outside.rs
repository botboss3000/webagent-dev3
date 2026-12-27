//! Runs that an outside agent started (`run.outside`, docs/outside-agents.md).
//!
//! A run of kind `call` carries one tool call and never has a model step: it runs the call,
//! ends, and once stopped it is over. Runs of kind `ask` and `child` keep their model steps.
//! For every kind the live check [`ChatAuthority::outside_allowed`] is asked wherever the
//! model grant is, and a critical call is never taken for something the person asked for.
use super::{config, models::ModelRecords, native, ports::*, Runtime};
use crate::context::abilities::Catalog;
use crate::ports::*;
use crate::tools::critical_guard::{self as guard, Mode};
use crate::tools::retry_guard::{Risk, REPEAT_ARG, REPEAT_REASON_ARG};
use anyhow::Result;
use serde_json::{json, Value};
use webagent_abilities::tool_definitions::{self, Effect};
use webagent_access as access;

/// Characters of the outside agent's own name that are ever shown.
const NAME_CHARS: usize = 80;

/// Tools that only mean something inside a run of this app's own agent or in a tab of the
/// app: an outside agent is never offered them. A rule about sense, never about rights.
pub const LEFT_OUT: [&str; 9] = [
    "background_calls_cancel",
    "background_calls_read",
    "context_assets",
    "prebuild_audit_dispute_result",
    "prebuild_audit_task_view",
    "prebuild_audit_verdict",
    "recall_compacted",
    "remember_automation_state",
    "set_app_view",
];

/// Names the endpoint for outside agents answers itself; no tool of this app may have them.
pub const RESERVED: [&str; 2] = ["check_request", "cancel_request"];

/// The chat a list of tools is for.
#[derive(Clone, Copy, Debug)]
pub enum ListFor<'a> {
    Chat(&'a str),
    /// One that is not made yet and will start in execution mode `mode`.
    New {
        mode: &'a str,
    },
}

/// Whether an outside agent started `run`, of whatever kind.
#[must_use]
pub fn started(run: &Value) -> bool {
    !run["outside"].is_null()
}

/// Whether `run` is one direct tool call without a model. A mark of an unknown kind counts as
/// one, so a run nobody understands never reaches a model.
#[must_use]
pub fn call(run: &Value) -> bool {
    started(run) && !matches!(run["outside"]["kind"].as_str(), Some("ask" | "child"))
}

/// What the loop does with a run at the top of a step.
#[derive(Debug, PartialEq, Eq)]
pub enum Next {
    /// Not a direct call: the ordinary rules.
    Ordinary,
    /// Run the call, or carry on with it.
    Execute,
    /// The call has its result.
    Finish,
    /// Only a model could go on from here.
    Refuse,
}

/// The next step of `run`.
#[must_use]
pub fn next(run: &Value) -> Next {
    if !call(run) {
        return Next::Ordinary;
    }
    if run["phase"] != "tools" {
        return Next::Refuse;
    }
    if !run["pending"].is_null() || !run["batch"].is_null() {
        return Next::Execute;
    }
    let calls = run["calls"].as_array().map_or(0, Vec::len) as u64;
    if run["call_index"].as_u64().unwrap_or(0) < calls {
        Next::Execute
    } else {
        Next::Finish
    }
}

/// A direct call nobody will resume: stopped or paused means cancelled, its reason kept.
pub fn settle(run: &mut Value) {
    if call(run) && matches!(run["status"].as_str(), Some("stopped" | "paused")) {
        run["status"] = json!("cancelled");
    }
}

/// The name the outside agent gave itself, as plain text of bounded length. Nobody checked it.
#[must_use]
pub fn client_name(run: &Value) -> String {
    let name: String = run["outside"]["client_name"]
        .as_str()
        .unwrap_or("")
        .chars()
        .filter(|c| !c.is_control())
        .take(NAME_CHARS)
        .collect();
    let name = name.trim();
    if name.is_empty() {
        "unknown".to_owned()
    } else {
        name.to_owned()
    }
}

/// The guard's record of a critical call in such a run. No model is asked and it never
/// passes: words an outside agent sent are not the person's own request.
#[must_use]
pub fn guard_record(run: &Value, mode: Mode) -> Value {
    let mut record = guard::record(None, Some("asked for by an outside agent"), mode, false);
    record["line"] = json!(format!(
        "Asked for by the outside agent \"{}\" (name not verified).",
        client_name(run)
    ));
    record
}

/// Tell the caller of `tool` how to repeat a call on purpose: its strict schema would
/// otherwise refuse the two arguments the repeat guard reads.
fn add_repeat_arguments(tool: &mut Value) {
    if let Some(properties) = tool["parameters"]["properties"].as_object_mut() {
        properties.insert(
            REPEAT_ARG.into(),
            json!({"type":"string","description":"Only to run the same call again on purpose: \
                the id the app named for the earlier call."}),
        );
        properties.insert(
            REPEAT_REASON_ARG.into(),
            json!({"type":"string","description":"Why it should run again."}),
        );
    }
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
        A: super::actions::Actions<S> + Clone + PartialEq,
        H: ChatAuthority<S>,
        M: ModuleBindings<S>,
        X: AgentPolicy<S>
            + MainGuidance<S>
            + NativePolicy
            + CredentialBindings<S>
            + super::followup::FollowupQueue<S>
            + native::NativeDispatch<S, C, B, H::Binding>,
    > Runtime<S, C, B, A, H, M, X>
{
    /// The abilities, their state and the execution mode of a chat of `agent` that is not made
    /// yet, as [`Self::ability_controls_for`] and [`Self::session_mode`] give them for one.
    async fn new_chat_controls(
        &self,
        requester: &str,
        agent: &str,
        mode: &str,
    ) -> Result<(Value, Value, Value)> {
        let scoped = self.store.for_agent(agent).await?;
        let mut visibility = self.native.abilities(scoped.records(), agent).await?;
        let access = self
            .chat
            .live_access(self.store.records(), requester, "", agent)
            .await?;
        access.capability_level.decorate_visibility(&mut visibility);
        let modes = self.native.modes(self.store.records(), agent).await?;
        let mode = X::resolve_mode(&modes, mode).unwrap_or_else(|_| X::removed_mode());
        let mode = json!({"revision":0,"execution_mode":mode["id"],"definition":mode});
        Ok((visibility, super::policy::default_session_abilities(), mode))
    }

    /// The tools an outside agent may call itself in chat `chat` of agent `agent` for account
    /// `requester`, by name. What the agent's own model would be offered, decided by the same
    /// functions, less [`LEFT_OUT`]. Each says besides its schema whether it reads or writes, is
    /// critical, and would wait for the person.
    pub async fn outside_tools(
        &self,
        chat: ListFor<'_>,
        requester: &str,
        agent: &str,
    ) -> Result<Vec<Value>> {
        let (sid, mut visibility, state, mode) = match chat {
            ListFor::Chat(sid) => {
                let (_, visibility, state) = self.ability_controls_for(sid, requester).await?;
                (
                    sid,
                    visibility,
                    state,
                    self.session_mode_for(sid, requester).await?,
                )
            }
            ListFor::New { mode } => {
                let (visibility, state, mode) =
                    self.new_chat_controls(requester, agent, mode).await?;
                ("", visibility, state, mode)
            }
        };
        self.hide_without_model_role(agent, &mut visibility, &state)
            .await?;
        let access = self
            .chat
            .live_access(self.store.records(), requester, sid, agent)
            .await?;
        let presence = self.abilities.step_presence();
        // A direct run starts with no ability loaded.
        let gates = self
            .abilities
            .tool_gates_in(&visibility, &state, &json!([]), &presence);
        let all = self.abilities.all_schemas();
        let mut tools =
            super::offered::offered_tools(self, &access, agent, &visibility, all, &gates);
        tools.retain(|tool| {
            tool["name"]
                .as_str()
                .is_some_and(|name| !LEFT_OUT.contains(&name) && !RESERVED.contains(&name))
        });
        // An outside agent reads no guidance that names its abilities, so the choices say them.
        let usable = self.abilities.skill_abilities(
            &visibility,
            &state,
            &|ability| access.ability_offered(ability),
            &|name| tools.iter().any(|tool| tool["name"] == name),
        );
        let lists = tools.iter_mut().find(|tool| tool["name"] == "list_skills");
        if let Some(asked) = lists
            .filter(|_| !usable.is_empty())
            .and_then(|tool| tool["parameters"]["properties"]["ability_id"].as_object_mut())
        {
            asked.insert("enum".into(), json!(usable));
        }
        let warn_only = !access.capability_level.runtime.critical_guard_on();
        for tool in &mut tools {
            let name = tool["name"].as_str().unwrap_or_default().to_owned();
            let gate = gates.get(&name).cloned().unwrap_or_default();
            // Decides for core tools too.
            let mut decision = self
                .live_tool_decision_gated(&access, &name, &visibility, &gate)
                .for_execution_mode(&mode)
                .for_schedule_approval(&mode, &name, &json!({}));
            // Outside agents never drive a person's own browser (until B5): a browser tool is
            // off unless the agent's chats use the server browser.
            if access::browser_choice::own_name(&name).is_some()
                && access::browser_choice::effective(&visibility)
                    != access::browser_choice::Browser::Server
            {
                decision.permission = access::Permission::Off;
            }
            let held = Self::guard_mode(&name, &visibility["settings"], warn_only);
            let to_auto = name == "set_execution_mode" && mode["execution_mode"] != "auto";
            let definition = tool_definitions::get(&name);
            tool["effect"] = json!(match definition.map(|definition| definition.effect) {
                Some(Effect::Read) => "read",
                _ => "write",
            });
            tool["critical"] = json!(definition.is_some_and(|definition| definition.critical));
            tool["asks_person"] = json!(
                decision.permission == access::Permission::Ask
                    || held == Some(Mode::Enforce)
                    || to_auto
            );
            if !matches!(A::retry(&name).risk, Risk::None | Risk::Exempt) {
                add_repeat_arguments(tool);
            }
        }
        tools.sort_by(|a, b| a["name"].as_str().cmp(&b["name"].as_str()));
        Ok(tools)
    }

    /// Put the call of a direct run in the chat, once and before it runs.
    pub(super) async fn journal_outside(&self, run: &mut Value) -> Result<()> {
        if run["outside"]["journaled"] == true {
            return Ok(());
        }
        run["outside"]["journaled"] = json!(true);
        let output = json!({"output":run["calls"]});
        self.store
            .save_run_observed(run, "model_output", &output)
            .await
    }

    /// End a direct run whose call has its result: no reply, no closing status, no notice.
    pub(super) async fn finish_outside(&self, mut run: Value) -> Result<()> {
        run["status"] = json!("completed");
        self.save(&mut run).await
    }

    /// End a direct run that only a model could carry on.
    pub(super) async fn refuse_outside(&self, mut run: Value) -> Result<()> {
        run["status"] = json!("cancelled");
        run["error"] = json!("An outside agent's call has no model step");
        self.save(&mut run).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn direct(phase: &str, index: u64) -> Value {
        json!({"outside":{"kind":"call"},"parked":true,"phase":phase,"call_index":index,
            "calls":[{"name":"get_time"}],"pending":null,"batch":null})
    }

    #[test]
    fn a_direct_call_runs_ends_and_never_reaches_a_model() {
        assert_eq!(next(&direct("tools", 0)), Next::Execute);
        assert_eq!(next(&direct("tools", 1)), Next::Finish);
        // A call that still waits or runs is not over, whatever the index says.
        let mut waiting = direct("tools", 1);
        waiting["pending"] = json!({"state":"waiting"});
        assert_eq!(next(&waiting), Next::Execute);
        for phase in ["model", "compacting", "", "other"] {
            for index in 0..2 {
                assert_eq!(next(&direct(phase, index)), Next::Refuse, "{phase}");
            }
        }
        assert_eq!(next(&json!({"outside":{"kind":"call"}})), Next::Refuse);
    }

    #[test]
    fn a_repeatable_write_says_how_to_repeat_it() {
        let mut tool = json!({"name":"w","parameters":{"type":"object",
            "properties":{"to":{"type":"string"}},"required":["to"],"additionalProperties":false}});
        add_repeat_arguments(&mut tool);
        let parameters = &tool["parameters"];
        assert!(parameters["properties"]["_repeat_of"].is_object());
        assert!(parameters["properties"]["_repeat_reason"].is_object());
        assert_eq!(parameters["required"], json!(["to"]));
    }

    #[test]
    fn only_asks_and_the_work_they_cause_keep_a_model() {
        for kind in [json!("call"), json!("other"), json!(null), json!(7)] {
            let mut run = direct("model", 0);
            run["outside"]["kind"] = kind;
            assert!(call(&run));
            assert_eq!(next(&run), Next::Refuse);
        }
        // A damaged mark is still a mark.
        assert!(call(&json!({"outside":true})));
        for kind in ["ask", "child"] {
            let mut run = direct("model", 0);
            run["outside"]["kind"] = json!(kind);
            assert!(started(&run) && !call(&run));
            assert_eq!(next(&run), Next::Ordinary);
        }
        assert!(!started(&json!({"phase":"model"})));
        assert_eq!(next(&json!({"phase":"model"})), Next::Ordinary);
    }

    #[test]
    fn a_stopped_direct_call_is_over() {
        for (kind, status, saved) in [
            ("call", "stopped", "cancelled"),
            ("call", "paused", "cancelled"),
            ("call", "waiting_approval", "waiting_approval"),
            ("call", "recovery", "recovery"),
            ("call", "failed", "failed"),
            ("ask", "stopped", "stopped"),
            ("child", "paused", "paused"),
        ] {
            let mut run = json!({"outside":{"kind":kind},"status":status,"error":"why"});
            settle(&mut run);
            assert_eq!(run["status"], saved, "{kind} {status}");
            assert_eq!(run["error"], "why");
        }
        let mut own = json!({"status":"stopped"});
        settle(&mut own);
        assert_eq!(own["status"], "stopped");
    }

    #[test]
    fn a_critical_call_of_an_outside_agent_never_passes_the_guard() {
        let run = json!({"outside":{"kind":"ask","client_name":"Cla\u{0}ude\n"}});
        for mode in [Mode::Enforce, Mode::Record] {
            let record = guard_record(&run, mode);
            assert_eq!(record["passed"], false);
            assert_eq!(
                record["line"],
                "Asked for by the outside agent \"Claude\" (name not verified)."
            );
            let mut pending = json!({});
            super::super::critical_guard::apply_guard(&mut pending, Some(record), mode);
            assert_eq!(pending["guard_hold"], json!(mode == Mode::Enforce));
        }
        let long = json!({"outside":{"client_name":"x".repeat(1_000_000)}});
        assert_eq!(client_name(&long).len(), NAME_CHARS);
        assert_eq!(
            client_name(&json!({"outside":{"client_name":" "}})),
            "unknown"
        );
    }
}
