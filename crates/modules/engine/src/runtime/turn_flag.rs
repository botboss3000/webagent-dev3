//! The decision-model half of the turn-end flag check (docs/task-progress.md): before a reply
//! that leaves task steps open gets a reminder, the agent's Decision default model says whether
//! the reply waits on the user or gives up. The run loop asks the Run status model instead when
//! this gives no answer. Nothing asked or answered here enters the chat.
use super::models::ModelRecords;
use super::ports::{
    AgentPolicy, ChatAuthority, ModuleBindings, RunObservation, RunPresentation, ScopedStorage,
};
use super::scout::lane_error;
use super::{config, Runtime};
use crate::ports::{AdmissionEffects, ChatEffects, NotificationEffects, UsageEffects};
use crate::tools::scout::MIN_CONFIDENCE;
use anyhow::{anyhow, Result};
use serde_json::{json, Map, Value};
use std::collections::BTreeMap;
use std::time::Duration;
use webagent_models::decision::{self, Choice, Question};
use webagent_models::model_selection::{FailoverState, ModelRole};
use webagent_models::provider::ProviderId;

/// The user waits for this answer before the reply is published or continued.
const LIMIT: Duration = Duration::from_secs(10);
/// The question's name in the decision request.
const ENDING: &str = "ending";
/// The start of the user's request, and the end of the reply (where it asks or gives up), that
/// the model reads.
const REQUEST_CHARS: usize = 400;
const REPLY_BYTES: usize = 8_000;

/// The status a decision model says a reply claims; `other` names no blocker.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Answer {
    pub flag: String,
    pub confidence: f64,
    pub model: String,
}

fn question() -> BTreeMap<String, Question> {
    let options = [
        (
            "needs_input",
            "The reply asks the user a question or for a decision and waits for the answer",
        ),
        (
            "failed",
            "The reply says the work could not be done and gives the reason",
        ),
        (
            "other",
            "Anything else: it reports progress, says what comes next, or says the work is done",
        ),
    ];
    let options: Map<String, Value> = options
        .into_iter()
        .map(|(flag, meaning)| (flag.to_owned(), json!(meaning)))
        .collect();
    BTreeMap::from([(
        ENDING.to_owned(),
        Question {
            instructions: "How does the agent's reply end its turn?".into(),
            options,
        },
    )])
}

/// The request for `model`: the start of the user's request and as much of the reply's end as
/// keeps the whole body within `budget` bytes.
fn body(model: &str, request: &str, reply: &str, budget: usize) -> Value {
    let request: String = request.chars().take(REQUEST_CHARS).collect();
    let mut keep = reply.len().min(REPLY_BYTES);
    loop {
        let tail = &reply[reply.ceil_char_boundary(reply.len() - keep)..];
        let state = json!({"user_request":request,"agent_reply":tail});
        let body = decision::request(model, state, &question());
        let over = body.to_string().len().saturating_sub(budget);
        if over == 0 || keep == 0 {
            return body;
        }
        keep = keep.saturating_sub(over);
    }
}

/// The answer in a model's choices; one under Scout's confidence bar is an error, so the
/// caller asks its next model.
fn answer(choices: &BTreeMap<String, Choice>, model: &str) -> Result<Answer> {
    let found = choices
        .get(ENDING)
        .ok_or_else(|| anyhow!("{model} gave no answer"))?;
    if found.confidence < MIN_CONFIDENCE {
        return Err(anyhow!(
            "{model}: confidence {:.2} under {MIN_CONFIDENCE}",
            found.confidence
        ));
    }
    Ok(Answer {
        flag: found.choice.clone(),
        confidence: found.confidence,
        model: model.to_owned(),
    })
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
    /// Which status `reply` claims, asked of `run`'s agent's Decision default model. `None` when
    /// the agent has none it may use; an error when the model fails, times out or is unsure.
    pub(super) async fn decision_flag(&self, run: &Value, reply: &str) -> Result<Option<Answer>> {
        let agent = run["agent_id"].as_str().unwrap_or("");
        let catalog = self.models().agent_model_catalog(agent).await?;
        let Ok(mut plan) = catalog.resolve_role(agent, ModelRole::DecisionDefault) else {
            return Ok(None);
        };
        plan.keep_first();
        let ask = async {
            self.pin_model_plan_in(&mut plan, run["session_id"].as_str())
                .await?;
            plan.candidates.truncate(1);
            let lane = json!({
                "agent_id": run["agent_id"],
                "session_id": run["session_id"],
                "requester_user_id": run["requester_user_id"],
                "selection_plan": plan,
                "failover_state": FailoverState::default(),
            });
            let (selection, tokens) = self.lane_selection(&lane).await.map_err(lane_error)?;
            let (model, request) = (&selection.model, run["request_text"].as_str().unwrap_or(""));
            let choices = if selection.provider == ProviderId::Local {
                // About four characters a token, as the critical tool guard counts them.
                let budget = decision::local_input_limit(model).await?.saturating_mul(4);
                decision::ask_local(model, &body(model, request, reply, budget), LIMIT).await?
            } else {
                let provider = webagent_models::providers::load(selection.provider)?
                    .ok_or_else(|| anyhow!("Decision provider file missing"))?;
                let body = body(model, request, reply, usize::MAX);
                decision::ask(&provider.base_url, tokens["api_key"].as_str(), &body, LIMIT).await?
            };
            answer(&choices, model)
        };
        tokio::time::timeout(LIMIT, ask)
            .await
            .map_err(|_| anyhow!("Decision model timed out"))?
            .map(Some)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_small_model_reads_the_end_of_the_reply() {
        let reply = format!(
            "{}é Which file should I use?",
            "Progress so far. ".repeat(900)
        );
        let small = body("laya", "Fix the bug", &reply, 512 * 4);
        assert!(small.to_string().len() <= 512 * 4);
        let shown = small["state"]["agent_reply"].as_str().unwrap();
        assert!(
            shown.ends_with("Which file should I use?") && shown.len() > 500,
            "{shown}"
        );
        assert_eq!(small["state"]["user_request"], "Fix the bug");
        let large = body("jev", &"x".repeat(5_000), &reply, usize::MAX);
        let shown = large["state"]["agent_reply"].as_str().unwrap();
        assert!((REPLY_BYTES - 4..=REPLY_BYTES).contains(&shown.len()));
        let request = large["state"]["user_request"].as_str().unwrap();
        assert_eq!(request.len(), REQUEST_CHARS);
        // No room at all still ends.
        assert_eq!(body("laya", "", &reply, 10)["state"]["agent_reply"], "");
    }

    #[test]
    fn an_unsure_answer_is_left_to_the_next_model() {
        let choices = |confidence| {
            let choice = "needs_input".to_owned();
            BTreeMap::from([(ENDING.to_owned(), Choice { choice, confidence })])
        };
        let sure = answer(&choices(0.9), "jev").unwrap();
        assert_eq!(
            (sure.flag.as_str(), sure.model.as_str()),
            ("needs_input", "jev")
        );
        assert!(answer(&choices(0.3), "jev").is_err());
        assert!(answer(&BTreeMap::new(), "jev").is_err());
    }
}
