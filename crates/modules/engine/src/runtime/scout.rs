//! Runs the Scout step (rules in `tools::scout`) on a finished result of a Scout tool
//! (`tools::scout::TOOLS`) whose call carried `focus`: a plain search first, then the agent's Scout
//! decision model (else its Decision default; with neither, its Helper text model answers the same
//! question), then its Helper text model (else its System default). Any failure returns the
//! tool's normal result; nothing Scout asks enters chat.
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
use webagent_models::model_selection::{Catalog, FailoverState, ModelRole, SelectionPlan};
use webagent_models::provider::{ProviderId, ProviderSelection};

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
        if let Some(mut event) = rules::measured(name, content, source_bytes, millis) {
            // SCOUT-CACHE: `measured` sees the first step's `picked_by` (the agent keeps it); only
            // the tracker's row says `cache`. Keep this here, not in `measured`.
            crate::scout_cache::counted(&mut event, content);
            let pool = ScopedStorage::application_pool(self.store.records());
            crate::scout_stats::record(pool, event).await;
        }
    }

    async fn scout_steps(&self, run_id: &str, name: &str, focus: &str, content: &mut Value) {
        if !rules::readable(name, content) {
            rules::strip(content);
            return;
        }
        // SCOUT-LIMITS: the live settings, read once per call; a failed read keeps the defaults.
        let limits = config::Config::<C>::read(&self.runtime_path)
            .map(|config| config.scout)
            .unwrap_or_default();
        let Some(source) = rules::with_limits(&limits, || rules::source(name, content)) else {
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
        if super::outside::call(&run) {
            rules::unchanged(content, focus, "A direct call uses no model of this app.");
            return;
        }
        // SCOUT-MODELS: the agent's models, read once per call: which models would pick now (part
        // of the memory key, so an administrator's change of either misses) and whether a decision
        // model is assigned (else the text model stands in).
        let agent = run["agent_id"].as_str().unwrap_or("").to_owned();
        let catalog = match self.models().agent_model_catalog(&agent).await {
            Ok(catalog) => catalog,
            Err(error) => {
                rules::unchanged(content, focus, &format!("Models: {error}"));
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
        // SCOUT-CACHE: a model pick made on exactly this text, for this person, agent, tool and
        // focus, is used again instead of asking a model (the ranges apply to the fresh source).
        let key = rules::source_text(name, content).map(|text| {
            crate::scout_cache::key(
                run["requester_user_id"].as_str().unwrap_or(""),
                &agent,
                name,
                text,
                focus,
                &limits,
                &crate::scout_cache::models(&catalog, &agent),
            )
        });
        let ttl = Duration::from_secs(limits.cache_minutes.saturating_mul(60));
        if let Some(pick) = key
            .as_ref()
            .filter(|_| limits.cache_entries > 0)
            .and_then(|key| crate::scout_cache::get(key, std::time::Instant::now(), ttl))
        {
            *content = rules::narrowed(content.take(), &source, focus, &pick.ranges, &pick.step);
            rules::refined(content, pick.refined_from);
            crate::scout_cache::mark(content);
            return;
        }
        let remember = |ranges: &[(usize, usize)],
                        step: &Step,
                        refined_from: Option<(usize, usize)>| {
            if let Some(key) = key.clone() {
                let pick = crate::scout_cache::Pick {
                    ranges: ranges.to_vec(),
                    step: step.clone(),
                    refined_from,
                };
                crate::scout_cache::put(key, pick, std::time::Instant::now(), limits.cache_entries);
            }
        };
        let mut reasons = Vec::new();
        match catalog.resolve_role(&agent, ModelRole::Scout) {
            Ok(_) => match self
                .scout_decision(
                    &catalog,
                    &agent,
                    run["session_id"].as_str(),
                    &source,
                    focus,
                    &lane,
                    &limits,
                )
                .await
            {
                Ok((ranges, step, refined_from)) => {
                    remember(&ranges, &step, refined_from);
                    *content = rules::narrowed(content.take(), &source, focus, &ranges, &step);
                    rules::refined(content, refined_from);
                    return;
                }
                Err(error) => reasons.push(format!("Scout model: {error}")),
            },
            // SCOUT-TEXT: no decision model assigned; a failing one still goes to the Helper.
            Err(error) => {
                reasons.push(format!("Scout model: {error}"));
                if limits.text_fallback {
                    match self
                        .scout_text(
                            &catalog,
                            &agent,
                            run["session_id"].as_str(),
                            &source,
                            focus,
                            &lane,
                            &limits,
                        )
                        .await
                    {
                        Ok((index, step)) => {
                            let section = &source.sections[index];
                            let span = [(section.start, section.end)];
                            remember(&span, &step, None);
                            *content =
                                rules::narrowed(content.take(), &source, focus, &span, &step);
                            return;
                        }
                        Err(error) => reasons.push(format!("Text pick: {error}")),
                    }
                }
            }
        }
        match self
            .scout_helper(
                &catalog,
                &agent,
                run["session_id"].as_str(),
                &source,
                focus,
                &lane,
                &limits,
            )
            .await
        {
            Ok((ranges, step)) => {
                remember(&ranges, &step, None);
                *content = rules::narrowed(content.take(), &source, focus, &ranges, &step);
                return;
            }
            Err(error) => reasons.push(format!("Helper model: {error}")),
        }
        rules::unchanged(content, focus, &reasons.join("; "));
    }

    async fn scout_plan(
        &self,
        catalog: &Catalog,
        agent: &str,
        sid: Option<&str>,
        role: ModelRole,
    ) -> Result<SelectionPlan> {
        let mut plan = catalog.resolve_role(agent, role)?;
        plan.keep_first();
        // Pinned against the run's own chat (a hidden Designer chat lifts its owner).
        self.pin_model_plan_in(&mut plan, sid).await?;
        plan.candidates.truncate(1);
        Ok(plan)
    }

    /// Step 2: the Scout model chooses one offered section; a pick under the confidence bar
    /// is an error, so the Helper is asked next. A long plain-text pick gets a second question
    /// over its small pieces (SCOUT-REFINE); a failed or unsure one keeps the whole chunk.
    async fn scout_decision(
        &self,
        catalog: &Catalog,
        agent: &str,
        sid: Option<&str>,
        source: &Source,
        focus: &str,
        lane: &(dyn Fn(SelectionPlan) -> Value + Send + Sync),
        limits: &rules::Limits,
    ) -> Result<(Vec<(usize, usize)>, Step, Option<(usize, usize)>)> {
        let plan = self
            .scout_plan(catalog, agent, sid, ModelRole::Scout)
            .await?;
        let lane = lane(plan);
        let (selection, tokens) = self.lane_selection(&lane).await.map_err(lane_error)?;
        let limit = Duration::from_secs(limits.decision_seconds);
        let offered = rules::ranked(source, focus);
        let (index, confidence) = self
            .ask_section(&selection, &tokens, source, focus, &offered, limit)
            .await?;
        if confidence < limits.min_confidence {
            return Err(anyhow!(
                "confidence {:.2} under {}",
                confidence,
                limits.min_confidence
            ));
        }
        let section = &source.sections[index];
        let mut span = (section.start, section.end);
        let mut refined_from = None;
        // A self-hosted model is shown only ranges and labels, which say nothing about pieces.
        if selection.provider != ProviderId::Local && rules::refinable(source, section, limits) {
            let pieces = rules::refine_source(source, section, limits.refine_lines);
            let offered = rules::ranked(&pieces, focus);
            if pieces.sections.len() > 1 {
                if let Ok((piece, sure)) = self
                    .ask_section(&selection, &tokens, &pieces, focus, &offered, limit)
                    .await
                {
                    if sure >= limits.min_confidence {
                        span = rules::refined_range(section, &pieces.sections[piece]);
                        refined_from = Some((section.start, section.end));
                    }
                }
            }
        }
        let step = Step::Decision {
            model: selection.model,
            confidence,
        };
        Ok((vec![span], step, refined_from))
    }

    /// One decision question over the `offered` sections of `source`: the chosen section and
    /// the model's confidence.
    async fn ask_section(
        &self,
        selection: &ProviderSelection,
        tokens: &Value,
        source: &Source,
        focus: &str,
        offered: &[usize],
        limit: Duration,
    ) -> Result<(usize, f64)> {
        use webagent_models::decision;
        let ask = async {
            if selection.provider == ProviderId::Local {
                // A self-hosted model reads little: offer only the line ranges and labels.
                let (state, questions) = rules::question(source, focus, offered, 0);
                let body = decision::request(&selection.model, state, &questions);
                decision::ask_local(&selection.model, &body, limit).await
            } else {
                let provider = webagent_models::providers::load(selection.provider)?
                    .ok_or_else(|| anyhow!("Decision provider file missing"))?;
                let (state, questions) = rules::question(source, focus, offered, rules::EXCERPT);
                let body = decision::request(&selection.model, state, &questions);
                decision::ask(&provider.base_url, tokens["api_key"].as_str(), &body, limit).await
            }
        };
        let choices = tokio::time::timeout(limit, ask)
            .await
            .map_err(|_| anyhow!("timed out"))??;
        let answer = choices.get("section").ok_or_else(|| anyhow!("no answer"))?;
        let index = rules::chosen(&answer.choice, source).ok_or_else(|| anyhow!("bad option"))?;
        Ok((index, answer.confidence))
    }

    /// Step 2 stand-in (SCOUT-TEXT): with no decision model assigned, the Helper's text model
    /// answers the same question in one line; only a `high` answer counts.
    async fn scout_text(
        &self,
        catalog: &Catalog,
        agent: &str,
        sid: Option<&str>,
        source: &Source,
        focus: &str,
        lane: &(dyn Fn(SelectionPlan) -> Value + Send + Sync),
        limits: &rules::Limits,
    ) -> Result<(usize, Step)> {
        let plan = self
            .scout_plan(catalog, agent, sid, ModelRole::Helper)
            .await?;
        let model = plan
            .candidates
            .first()
            .map(|c| c.upstream_model.clone())
            .unwrap_or_default();
        let lane = lane(plan);
        let offered = rules::ranked(source, focus);
        let text = rules::text_pick_prompt(source, focus, &offered);
        let input = vec![json!({"role":"user","content":text})];
        let reply = tokio::time::timeout(
            Duration::from_secs(limits.decision_seconds),
            self.lane_answer_gated(&lane, input, rules::TEXT_PICK_INSTRUCTIONS, false),
        )
        .await
        .map_err(|_| anyhow!("timed out"))?
        .map_err(lane_error)?;
        let index = rules::text_pick_answer(&reply, source, &offered)
            .ok_or_else(|| anyhow!("no confident pick"))?;
        Ok((index, Step::Text { model }))
    }

    /// Step 3: the Helper names line ranges and a summary; the ranges are checked.
    async fn scout_helper(
        &self,
        catalog: &Catalog,
        agent: &str,
        sid: Option<&str>,
        source: &Source,
        focus: &str,
        lane: &(dyn Fn(SelectionPlan) -> Value + Send + Sync),
        limits: &rules::Limits,
    ) -> Result<(Vec<(usize, usize)>, Step)> {
        let plan = self
            .scout_plan(catalog, agent, sid, ModelRole::Helper)
            .await?;
        let model = plan
            .candidates
            .first()
            .map(|c| c.upstream_model.clone())
            .unwrap_or_default();
        let lane = lane(plan);
        let text = rules::with_limits(limits, || rules::helper_input(source, focus));
        let input = vec![json!({"role":"user","content":text})];
        let answer = tokio::time::timeout(
            Duration::from_secs(limits.helper_seconds),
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
