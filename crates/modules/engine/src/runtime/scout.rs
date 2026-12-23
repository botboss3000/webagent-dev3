//! Runs the Scout step (rules in `tools::scout`) on a finished result of a Scout tool
//! (`tools::scout::TOOLS`) whose call carried `focus`: a plain search first, then the agent's Scout
//! decision model (else its Decision default), then its Helper text model (else its System
//! default). Any failure returns the tool's normal result; nothing Scout asks enters chat.
use super::lane::LaneError;
use super::models::ModelRecords;
use super::ports::{
    AgentPolicy, ChatAuthority, ModuleBindings, RunObservation, RunPresentation, ScopedStorage,
};
use super::{config, Runtime};
use crate::ports::{AdmissionEffects, ChatEffects, NotificationEffects, UsageEffects};
use crate::tools::scout::{self as rules, Source, Step};
use anyhow::{anyhow, Result};
use serde_json::{json, Value};
use std::time::Duration;
use webagent_models::model_selection::{FailoverState, ModelRole, SelectionPlan};
use webagent_models::provider::ProviderId;

/// Each model gets at most this long; past it the next step (or the normal result) follows.
const DECISION_SECONDS: u64 = 20;
const HELPER_SECONDS: u64 = 60;

pub(super) fn lane_error(error: LaneError) -> anyhow::Error {
    match error {
        LaneError::Rejected(_, message) => anyhow!(message),
        LaneError::Dispatch(error) | LaneError::Internal(error) => error,
    }
}

impl<
        S: ScopedStorage
            + ChatEffects
            + AdmissionEffects
            + NotificationEffects
            + UsageEffects
            + RunObservation
            + RunPresentation
            + ModelRecords,
        C: config::SchemaCatalog,
        B: Send + Sync,
        A: Send + Sync,
        H: ChatAuthority<S>,
        M: ModuleBindings<S>,
        X: AgentPolicy<S>,
    > Runtime<S, C, B, A, H, M, X>
{
    /// Narrows `content`, the result of call `name` with `focus` in run `run_id`, to the part
    /// matching the focus. Leaves the normal result (without the worker's whole text) when the
    /// result is short, not a success, or no step finds a part.
    pub async fn scout(&self, run_id: &str, name: &str, focus: &str, content: &mut Value) {
        let started = std::time::Instant::now();
        let source_bytes = rules::source_bytes(name, content);
        self.scout_steps(run_id, name, focus, content).await;
        let millis = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);
        if let Some(event) = rules::measured(name, content, source_bytes, millis) {
            let pool = ScopedStorage::application_pool(self.store.records());
            crate::scout_stats::record(pool, event).await;
        }
    }

    async fn scout_steps(&self, run_id: &str, name: &str, focus: &str, content: &mut Value) {
        if !rules::readable(name, content) {
            rules::strip(content);
            return;
        }
        let Some(source) = rules::source(name, content) else {
            rules::unchanged(
                content,
                focus,
                "The result is short, too large for Scout, or has no text to narrow.",
            );
            return;
        };
        if let Some(index) = rules::search_pick(&source, focus) {
            let section = &source.sections[index];
            let span = [(section.start, section.end)];
            *content = rules::narrowed(content.take(), &source, focus, &span, &Step::Search);
            return;
        }
        let run = match self.run_fields(run_id).await {
            Ok(run) => run,
            Err(_) => {
                rules::unchanged(content, focus, "The run could not be read.");
                return;
            }
        };
        let lane = |plan: SelectionPlan| {
            json!({
                "agent_id": run["agent_id"],
                "session_id": run["session_id"],
                "requester_user_id": run["requester_user_id"],
                "selection_plan": plan,
                "failover_state": FailoverState::default(),
            })
        };
        let mut reasons = Vec::new();
        match self.scout_decision(&run, &source, focus, &lane).await {
            Ok((index, step)) => {
                let section = &source.sections[index];
                let span = [(section.start, section.end)];
                *content = rules::narrowed(content.take(), &source, focus, &span, &step);
                return;
            }
            Err(error) => reasons.push(format!("Scout model: {error}")),
        }
        match self.scout_helper(&run, &source, focus, &lane).await {
            Ok((ranges, step)) => {
                *content = rules::narrowed(content.take(), &source, focus, &ranges, &step);
                return;
            }
            Err(error) => reasons.push(format!("Helper model: {error}")),
        }
        rules::unchanged(content, focus, &reasons.join("; "));
    }

    async fn scout_plan(&self, run: &Value, role: ModelRole) -> Result<SelectionPlan> {
        let agent = run["agent_id"].as_str().unwrap_or("");
        let mut plan = self
            .models()
            .agent_model_catalog(agent)
            .await?
            .resolve_role(agent, role)?;
        plan.candidates.truncate(1);
        self.pin_model_plan(&mut plan).await?;
        Ok(plan)
    }

    /// Step 2: the Scout model chooses one offered section; a pick under the confidence bar
    /// is an error, so the Helper is asked next.
    async fn scout_decision(
        &self,
        run: &Value,
        source: &Source,
        focus: &str,
        lane: &(dyn Fn(SelectionPlan) -> Value + Send + Sync),
    ) -> Result<(usize, Step)> {
        use webagent_models::decision;
        let plan = self.scout_plan(run, ModelRole::Scout).await?;
        let lane = lane(plan);
        let (selection, tokens) = self.lane_selection(&lane).await.map_err(lane_error)?;
        let offered = rules::ranked(source, focus);
        let limit = Duration::from_secs(DECISION_SECONDS);
        let ask = async {
            if selection.provider == ProviderId::Local {
                // A self-hosted model reads little: offer only the line ranges and labels.
                let (state, questions) = rules::question(source, focus, &offered, 0);
                let body = decision::request(&selection.model, state, &questions);
                decision::ask_local(&selection.model, &body, limit).await
            } else {
                let provider = webagent_models::providers::load(selection.provider)?
                    .ok_or_else(|| anyhow!("Decision provider file missing"))?;
                let (state, questions) = rules::question(source, focus, &offered, rules::EXCERPT);
                let body = decision::request(&selection.model, state, &questions);
                decision::ask(&provider.base_url, tokens["api_key"].as_str(), &body, limit).await
            }
        };
        let choices = tokio::time::timeout(limit, ask)
            .await
            .map_err(|_| anyhow!("timed out"))??;
        let answer = choices.get("section").ok_or_else(|| anyhow!("no answer"))?;
        let index = rules::chosen(&answer.choice, source).ok_or_else(|| anyhow!("bad option"))?;
        if answer.confidence < rules::MIN_CONFIDENCE {
            return Err(anyhow!(
                "confidence {:.2} under {}",
                answer.confidence,
                rules::MIN_CONFIDENCE
            ));
        }
        Ok((
            index,
            Step::Decision {
                model: selection.model,
                confidence: answer.confidence,
            },
        ))
    }

    /// Step 3: the Helper names line ranges and a summary; the ranges are checked.
    async fn scout_helper(
        &self,
        run: &Value,
        source: &Source,
        focus: &str,
        lane: &(dyn Fn(SelectionPlan) -> Value + Send + Sync),
    ) -> Result<(Vec<(usize, usize)>, Step)> {
        let plan = self.scout_plan(run, ModelRole::Helper).await?;
        let model = plan
            .candidates
            .first()
            .map(|c| c.upstream_model.clone())
            .unwrap_or_default();
        let lane = lane(plan);
        let input = vec![json!({"role":"user","content":rules::helper_input(source, focus)})];
        let answer = tokio::time::timeout(
            Duration::from_secs(HELPER_SECONDS),
            self.lane_answer_gated(&lane, input, rules::HELPER_INSTRUCTIONS, false),
        )
        .await
        .map_err(|_| anyhow!("timed out"))?
        .map_err(lane_error)?;
        let (summary, ranges) = rules::helper_answer(&answer, source)
            .ok_or_else(|| anyhow!("no usable line ranges"))?;
        Ok((ranges, Step::Helper { model, summary }))
    }
}
