//! Core configuration/storage adapter for the pure context library.
use anyhow::{anyhow, Result};
#[cfg(test)]
use serde_json::{json, Value};
#[cfg(test)]
use sha2::{Digest, Sha256};
pub use webagent_context_contracts::context_compaction::*;
use webagent_models::compaction::{AgentCompaction, Limits};
use webagent_models::model_selection::Retired;
/// The agent-wide compaction settings (the Model page's Context compaction card) over the
/// app file, which holds every app-wide default and the bounds all settings must satisfy.
/// The agent sets one ceiling and output reservation for every model; each model's own
/// trigger, cache timeout and summarizer live in its row of the agent's model roster. Values
/// saved here before they moved or were retired are dropped on load.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AgentThresholds {
    /// Summary trigger for models whose row leaves it blank, as a percentage of their
    /// ceiling (never past the fold point); absent is the models module's default.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub trigger_percent: Option<usize>,
    /// One ceiling and output reservation for every model of the agent, in tokens; absent is
    /// each model's own limit and the app's reservation. Stored under their own names: the
    /// plain names held per-model values once, retired below.
    #[serde(
        default,
        rename = "agent_ceiling_tokens",
        skip_serializing_if = "Option::is_none"
    )]
    pub ceiling_tokens: Option<usize>,
    #[serde(
        default,
        rename = "agent_output_tokens",
        skip_serializing_if = "Option::is_none"
    )]
    pub output_tokens: Option<usize>,
    /// Absent keeps the app's tail percentage of the ceiling and its floor.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tail_percent: Option<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tail_floor_tokens: Option<usize>,
    /// Absent keeps the app's summary output budget.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub summary_tokens: Option<usize>,
    /// Absent keeps the app's summary size limit and its reserved room.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_summary_bytes: Option<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub summary_reserve_bytes: Option<usize>,
    /// Absent keeps the app's merge percentage, merge floor and requested-fold threshold.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub merge_percent: Option<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub merge_floor_tokens: Option<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub min_fold_tokens: Option<usize>,
    /// Experimental: keep the provider cache warm between calls; absent means off.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub keep_alive: Option<KeepAlive>,
    /// Fold on the Compaction model before the first call after the cache was lost.
    #[serde(default = "on", skip_serializing_if = "is_on")]
    pub fold_when_cache_lost: bool,
    /// Per-model values saved here before they moved to each model's row; dropped on load.
    #[serde(default, rename = "trigger_tokens", skip_serializing)]
    pub retired_trigger_tokens: Retired,
    #[serde(default, rename = "ceiling_tokens", skip_serializing)]
    pub retired_ceiling_tokens: Retired,
    #[serde(default, rename = "output_tokens", skip_serializing)]
    pub retired_output_tokens: Retired,
    #[serde(default, rename = "cache_timeout_minutes", skip_serializing)]
    pub retired_cache_timeout_minutes: Retired,
    #[serde(default, rename = "summarizer", skip_serializing)]
    pub retired_summarizer: Retired,
    /// Retired with the slider card (2026-12): the tail and merge caps, the summary input
    /// limit, the tool-result preview and fold by tasks; dropped on load.
    #[serde(default, rename = "tail_tokens", skip_serializing)]
    pub retired_tail_tokens: Retired,
    #[serde(default, rename = "merge_tokens", skip_serializing)]
    pub retired_merge_tokens: Retired,
    #[serde(default, rename = "max_source_bytes", skip_serializing)]
    pub retired_max_source_bytes: Retired,
    #[serde(default, rename = "tool_result_preview_bytes", skip_serializing)]
    pub retired_tool_result_preview_bytes: Retired,
    #[serde(default, rename = "fold_tasks_retained", skip_serializing)]
    pub retired_fold_tasks_retained: Retired,
}

fn on() -> bool {
    true
}
fn is_on(value: &bool) -> bool {
    *value
}

/// The keep-alive settings moved to the models module with the Model page's compaction card.
pub use webagent_models::compaction::KeepAlive;

/// An agent-wide size in bytes as the Model page shows it, in tokens.
fn tokens(bytes: Option<usize>) -> Option<usize> {
    bytes.map(|bytes| bytes / webagent_models::compaction::SETTING_BYTES_PER_TOKEN)
}

/// An agent-wide size from the Model page, in tokens, as the policy keeps it, in bytes.
fn bytes(tokens: Option<usize>) -> Option<usize> {
    tokens.map(|tokens| tokens * webagent_models::compaction::SETTING_BYTES_PER_TOKEN)
}

impl Default for AgentThresholds {
    /// No agent override: every value is the app file's.
    fn default() -> Self {
        Self {
            trigger_percent: None,
            ceiling_tokens: None,
            output_tokens: None,
            tail_percent: None,
            tail_floor_tokens: None,
            summary_tokens: None,
            max_summary_bytes: None,
            summary_reserve_bytes: None,
            merge_percent: None,
            merge_floor_tokens: None,
            min_fold_tokens: None,
            keep_alive: None,
            fold_when_cache_lost: true,
            retired_trigger_tokens: Retired,
            retired_ceiling_tokens: Retired,
            retired_output_tokens: Retired,
            retired_cache_timeout_minutes: Retired,
            retired_summarizer: Retired,
            retired_tail_tokens: Retired,
            retired_merge_tokens: Retired,
            retired_max_source_bytes: Retired,
            retired_tool_result_preview_bytes: Retired,
            retired_fold_tasks_retained: Retired,
        }
    }
}

impl AgentThresholds {
    /// The app file's settings with no agent override.
    pub fn from_defaults(_defaults: &Config) -> Self {
        Self::default()
    }

    /// The agent-wide part the Model page's Context compaction card edits.
    pub fn agent_wide(&self) -> AgentCompaction {
        AgentCompaction {
            trigger_percent: self.trigger_percent,
            ceiling_tokens: self.ceiling_tokens,
            output_tokens: self.output_tokens,
            tail_percent: self.tail_percent,
            tail_floor_tokens: self.tail_floor_tokens,
            summary_tokens: self.summary_tokens,
            max_summary_tokens: tokens(self.max_summary_bytes),
            summary_reserve_tokens: tokens(self.summary_reserve_bytes),
            merge_percent: self.merge_percent,
            merge_floor_tokens: self.merge_floor_tokens,
            min_fold_tokens: self.min_fold_tokens,
            keep_alive: self.keep_alive,
            fold_when_cache_lost: self.fold_when_cache_lost,
            ..AgentCompaction::default()
        }
    }

    /// Replace the agent-wide settings with published Model page settings.
    pub fn set_agent_wide(&mut self, settings: &AgentCompaction, _defaults: &Config) {
        self.trigger_percent = settings.trigger_percent;
        self.ceiling_tokens = settings.ceiling_tokens;
        self.output_tokens = settings.output_tokens;
        self.tail_percent = settings.tail_percent;
        self.tail_floor_tokens = settings.tail_floor_tokens;
        self.summary_tokens = settings.summary_tokens;
        self.max_summary_bytes = bytes(settings.max_summary_tokens);
        self.summary_reserve_bytes = bytes(settings.summary_reserve_tokens);
        self.merge_percent = settings.merge_percent;
        self.merge_floor_tokens = settings.merge_floor_tokens;
        self.min_fold_tokens = settings.min_fold_tokens;
        self.keep_alive = settings.keep_alive;
        self.fold_when_cache_lost = settings.fold_when_cache_lost;
    }

    /// The policy for calls on one model: the app file, this agent's settings and that
    /// model's limits (`webagent_models::compaction::limits` over [`Self::agent_wide`]).
    /// `None` (a model with no known window and no agent ceiling) keeps the app file's
    /// trigger, ceiling and output allowance. The tail and merge shares are taken of the
    /// model's whole ceiling. App-wide summary safety limits always apply.
    pub fn apply(&self, defaults: &Config, limits: Option<&Limits>) -> Result<Config> {
        let mut effective = defaults.clone();
        if let Some(limits) = limits {
            effective.trigger_tokens = limits.trigger_tokens;
            // The run stops to fold at the fold point, inside the model's ceiling.
            effective.ceiling_tokens = Some(limits.fold_tokens);
            effective.output_tokens = Some(limits.output_tokens);
            effective.model_ceiling_tokens = Some(limits.ceiling_tokens);
        }
        if let Some(percent) = self.tail_percent {
            effective.tail_percent = percent;
        }
        if let Some(tokens) = self.tail_floor_tokens {
            effective.tail_floor_tokens = tokens;
        }
        if let Some(tokens) = self.summary_tokens {
            effective.summary_tokens = tokens;
        }
        if let Some(bytes) = self.max_summary_bytes {
            effective.max_summary_bytes = bytes;
        }
        match self.summary_reserve_bytes {
            Some(bytes) => effective.summary_reserve_bytes = bytes,
            // A larger block limit with no reserve of its own keeps room for a whole block.
            None if self.max_summary_bytes.is_some() => {
                effective.summary_reserve_bytes = effective
                    .summary_reserve_bytes
                    .max(effective.max_summary_bytes)
                    .min(MAX_SUMMARY_RESERVE_BYTES);
            }
            None => {}
        }
        if let Some(percent) = self.merge_percent {
            effective.merge_percent = percent;
        }
        if let Some(tokens) = self.merge_floor_tokens {
            effective.merge_floor_tokens = tokens;
        }
        if let Some(tokens) = self.min_fold_tokens {
            effective.min_fold_tokens = tokens;
        }
        effective.validate()?;
        Ok(effective)
    }

    /// The policy for a fold that ignores the size trigger (`/compact`), and the check of the
    /// agent-wide settings on their own: no model limit constrains them. How the verbatim
    /// tail and summary allowance fit each model's trigger is a Model page publish check.
    pub fn planning(&self, defaults: &Config) -> Result<Config> {
        let open = Limits {
            trigger_tokens: webagent_models::compaction::MAX_TOKENS,
            ceiling_tokens: webagent_models::compaction::MAX_TOKENS,
            output_tokens: defaults
                .output_tokens
                .unwrap_or(webagent_models::compaction::DEFAULT_OUTPUT_TOKENS),
            input_tokens: webagent_models::compaction::MAX_TOKENS,
            fold_tokens: webagent_models::compaction::MAX_TOKENS,
        };
        let mut config = self.apply(defaults, Some(&open))?;
        // No model is named: the tail and merge shares are taken of the app file's ceiling,
        // not of the open 10M-token limit.
        config.model_ceiling_tokens = Some(defaults.ceiling());
        Ok(config)
    }
}

/// Load and unseal agent-owned policy in the core; the pure component never accesses storage.
pub async fn agent_thresholds(
    store: &impl crate::ports::AgentMetadata,
    agent_id: &str,
) -> Result<Option<AgentThresholds>> {
    let blob: Vec<u8> = sqlx::query_scalar("SELECT metadata FROM agents WHERE id=?")
        .bind(agent_id)
        .fetch_one(store.agent_pool())
        .await?;
    let metadata = store.unseal(&blob)?;
    if metadata["compaction_thresholds"].is_null() {
        return Ok(None);
    }
    Ok(Some(serde_json::from_value(
        metadata["compaction_thresholds"].clone(),
    )?))
}

/// Live compaction policy, relative to the checkout.
pub const LIVE_COMPACTION: &str = "config/context/context-compaction.json";

/// Runtime configuration adapter: storage and filesystem authority stay in the core.
#[derive(Debug, Clone, serde::Serialize)]
#[serde(transparent)]
pub struct Config(pub webagent_context_contracts::context_compaction::Config);
/// Resolve host-owned summary instructions after decoding persisted policy; the JSON cannot override them.
impl<'de> serde::Deserialize<'de> for Config {
    fn deserialize<D: serde::Deserializer<'de>>(
        deserializer: D,
    ) -> std::result::Result<Self, D::Error> {
        let mut policy=<webagent_context_contracts::context_compaction::Config as serde::Deserialize>::deserialize(deserializer)?;
        policy.summary_instructions =
            webagent_context_contracts::compatibility::ENGINE_INSTRUCTION_SEED.to_owned();
        // The measured token ratio is resolved per model call, never read from the file.
        policy.bytes_per_token = None;
        Ok(Self(policy))
    }
}
impl std::ops::Deref for Config {
    type Target = webagent_context_contracts::context_compaction::Config;
    fn deref(&self) -> &Self::Target {
        &self.0
    }
}
impl std::ops::DerefMut for Config {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.0
    }
}
impl Config {
    /// The live policy file (`live-files.json`), relative to the checkout.
    pub fn configured_path() -> std::path::PathBuf {
        std::path::PathBuf::from(LIVE_COMPACTION)
    }
    /// Load the live policy with the same strict validation used for every read.
    pub fn configured() -> Result<Self> {
        Self::read(&Self::configured_path())
    }
    /// Decode policy through the core adapter so host-owned summary instructions cannot be overridden.
    /// A relative path is the live file; an absolute path is read as is (fixtures).
    pub fn read(path: &std::path::Path) -> Result<Self> {
        let parse = |bytes: &[u8]| -> Result<Self> {
            let config: Self = serde_json::from_slice(bytes)?;
            config.validate()?;
            Ok(config)
        };
        webagent_configuration::live::parsed_path(path, 64 * 1024, parse)
    }
    /// Same temp/fsync/rename discipline as loop-runtime.json.
    /// Fixture and explicit-file writes; the live file is saved through the broker.
    pub fn persist(&self, path: &std::path::Path) -> Result<()> {
        use std::io::Write;
        self.validate()?;
        if path.is_relative() {
            anyhow::bail!("Live compaction policy is saved through the broker");
        }
        let parent = path
            .parent()
            .ok_or_else(|| anyhow!("Config parent missing"))?;
        std::fs::create_dir_all(parent)?;
        let temp = parent.join(format!(".context-compaction.{}.tmp", uuid::Uuid::new_v4()));
        let result = (|| -> Result<()> {
            let mut file = std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&temp)?;
            file.write_all(&serde_json::to_vec_pretty(self)?)?;
            file.sync_all()?;
            std::fs::rename(&temp, path)?;
            webagent_platform::sync_dir(parent)?;
            Ok(())
        })();
        if result.is_err() {
            let _ = std::fs::remove_file(temp);
        }
        result
    }
}

#[cfg(test)]
/// Settings with fixed values for these tests. The shipped file is live, so a permitted change
/// to it must not decide how they end.
pub(crate) fn fixed_config() -> Config {
    Config::read(std::path::Path::new(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/fixtures/context-compaction.json"
    )))
    .unwrap()
}

#[cfg(test)]
/// Keep legacy byte-budget characterization on the same shared planner as production policy.
fn plan(input: &[Value], max_bytes: usize, reserve_bytes: usize) -> Result<Option<Plan>> {
    let mut config = fixed_config();
    config.summary_reserve_bytes = reserve_bytes;
    plan_with_config(input, max_bytes, &config, false, false)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn oversized_tool_result_is_bounded_once_and_keeps_provenance() {
        let full = json!({"status":"success","output":"\\n".repeat(500_000)}).to_string();
        let hash = hex::encode(Sha256::digest(full.as_bytes()));
        let mut input =
            vec![json!({"type":"function_call_output","call_id":"big-search","output":full})];
        assert!(project_tool_results(&mut input, 8192).unwrap());
        let receipt = input[0]["output"].as_str().unwrap();
        assert!(receipt.len() <= 8192);
        let parsed: Value = serde_json::from_str(receipt).unwrap();
        assert_eq!(parsed["status"], "success");
        assert_eq!(parsed["output"]["sha256"], hash);
        assert_eq!(parsed["output"]["call_id"], "big-search");
        assert!(parsed["output"]["context_truncated"].as_bool().unwrap());
        let once = input.clone();
        assert!(!project_tool_results(&mut input, 8192).unwrap());
        assert_eq!(input, once);
    }

    #[test]
    fn loader_acknowledgments_pass_unchanged_to_replay_and_summary() {
        let config = fixed_config();
        for name in ["load_skill"] {
            let output = json!({"status":"success","output":{"status":"loaded",
                "scope":"run","context_source":"live_skill_catalog"}})
            .to_string();
            let mut input = vec![
                json!({"type":"function_call","call_id":"load","name":name,"arguments":"{}"}),
                json!({"type":"function_call_output","call_id":"load","output":output}),
            ];
            let original = input.clone();
            assert!(!project_tool_results(&mut input, 8192).unwrap());
            assert_eq!(input, original);
            assert!(config
                .prompt_source(&input, true)
                .unwrap()
                .contains("live_skill_catalog"));
        }
    }

    #[test]
    fn large_history_folds_in_stages_with_bounded_sources() {
        let mut config = rolling_config();
        config.max_source_bytes = 6000;
        let mut input = vec![
            user("long task"),
            call("first"),
            json!({"type":"function_call_output","call_id":"first","output":"x".repeat(3500)}),
            call("second"),
            json!({"type":"function_call_output","call_id":"second","output":"y".repeat(3500)}),
            user("finish"),
        ];
        // Shortened summary sources may fold everything at once; any staged fold stays bounded.
        let mut folds = 0;
        while let Some(plan) = plan_rolling(&input, 4000, &config).unwrap() {
            assert!(config.summary_source(&plan.source).unwrap().len() <= config.max_source_bytes);
            input = apply_summary(&input, &plan, "searches done").unwrap();
            folds += 1;
            assert!(folds <= 2);
        }
        assert!(folds >= 1);
        assert!(serde_json::to_vec(&input).unwrap().len() <= 4000);
    }

    #[test]
    fn reasoning_projection_is_idempotent_and_keeps_visible_content() {
        let source = vec![
            json!({"type":"reasoning","encrypted_content":"opaque"}),
            json!({"type":"message","role":"assistant","content":"answer",
                "deepseek_reasoning":"hidden"}),
            json!({"role":"user","content":"next"}),
        ];
        let once = recall_source(&source);
        assert_eq!(once.len(), 2);
        assert_eq!(once[0]["content"], "answer");
        assert!(once[0].get("deepseek_reasoning").is_none());
        assert_eq!(recall_source(&once), once);
        assert_eq!(source[0]["encrypted_content"], "opaque");
    }

    fn user(text: &str) -> Value {
        json!({"role":"user","content":text})
    }
    fn assistant(text: &str) -> Value {
        json!({"type":"message","role":"assistant","content":[{"type":"output_text","text":text}]})
    }
    fn call(id: &str) -> Value {
        json!({"type":"function_call","call_id":id,"name":"file_read","arguments":"{}"})
    }
    fn output(id: &str) -> Value {
        json!({"type":"function_call_output","call_id":id,"output":"{}"})
    }

    #[test]
    fn fitting_input_needs_no_compaction() {
        assert!(plan(&[user("hello")], 1024, 100).unwrap().is_none());
    }

    #[test]
    fn retains_complete_latest_tool_exchange() {
        let input = vec![
            user(&"old".repeat(120)),
            assistant("old answer"),
            user("new task"),
            call("c1"),
            output("c1"),
            assistant("new answer"),
        ];
        let latest = serde_json::to_vec(&input[2..]).unwrap().len();
        let max = latest + 160;
        let planned = plan(&input, max, 65).unwrap().unwrap();
        assert_eq!(planned.drop_until, 2);
        assert_eq!(planned.source, input[..2]);
        let compacted = apply_summary(&input, &planned, "Old request was completed.").unwrap();
        assert_eq!(&compacted[1..], &input[2..]);
        assert_eq!(compacted[0]["role"], "user");
        assert!(plan(&compacted, max, 65).unwrap().is_none());
    }

    #[test]
    fn does_not_split_unanswered_tool_call() {
        let input = vec![
            user(&"old".repeat(120)),
            call("c1"),
            user("new task"),
            assistant("answer"),
        ];
        assert!(plan(&input, 140, 40).is_err());
    }

    #[test]
    fn stale_plan_and_oversized_summary_are_rejected() {
        let input = vec![
            user(&"old".repeat(120)),
            assistant("done"),
            user("new task"),
        ];
        let planned = plan(&input, 180, 80).unwrap().unwrap();
        let mut changed = input.clone();
        changed[0] = user("changed");
        assert!(apply_summary(&changed, &planned, "memory").is_err());
        assert!(apply_summary(&input, &planned, "").is_err());
        assert!(apply_summary(&input, &planned, &"x".repeat(81)).is_err());
    }

    #[test]
    fn cannot_discard_the_only_user_turn() {
        assert!(plan(&[user(&"x".repeat(500))], 200, 50).is_err());
    }

    #[test]
    fn compacts_completed_work_within_one_user_task() {
        let input = vec![
            user("Investigate the issue and finish the repair"),
            call("first"),
            json!({"type":"function_call_output","call_id":"first","output":"x".repeat(2000)}),
            call("second"),
            output("second"),
        ];
        let planned = plan(&input, 700, 250).unwrap().unwrap();
        assert_eq!(planned.boundary, Boundary::CompletedToolExchange);
        assert_eq!(planned.drop_until, 3);
        let compacted = apply_summary(
            &input,
            &planned,
            "The issue is under investigation. First read completed; repair remains pending.",
        )
        .unwrap();
        assert_eq!(&compacted[1..], &input[3..]);
        assert!(compacted[0]["content"]
            .as_str()
            .unwrap()
            .contains("Active task progress"));
        assert!(plan(&compacted, 700, 250).unwrap().is_none());
    }

    #[test]
    fn active_compaction_rejects_mismatched_tool_results() {
        let input = vec![
            user("Do work"),
            call("first"),
            json!({"type":"function_call_output","call_id":"first","output":"x".repeat(2000)}),
            call("second"),
            json!({"type":"function_call_output","call_id":"unknown","output":"bad"}),
        ];
        assert!(plan(&input, 700, 250).is_err());
    }
    fn rolling_config() -> Config {
        let mut c = fixed_config();
        c.trigger_tokens = 150;
        c.tail_tokens = 40;
        c.summary_tokens = 20;
        c.summary_reserve_bytes = 300;
        c
    }

    #[test]
    fn system_budget_triggers_before_configured_history_threshold() {
        let mut c = fixed_config();
        c.summarizer = Summarizer::System;
        c.trigger_tokens = 150_000;
        c.tail_tokens = 40_000;
        c.summary_reserve_bytes = 300;
        let input = vec![
            user(&"old".repeat(500)),
            assistant("done"),
            user(&"recent".repeat(500)),
            assistant("done"),
            user("continue"),
        ];
        let budget = c.summary_envelope_bytes(&input[..2]).unwrap() + 100;
        assert!(plan_rolling(&input, 262144, &c).unwrap().is_none());
        c.system_input_budget = Some(budget);
        let plan = plan_rolling(&input, 262144, &c).unwrap().unwrap();
        assert_eq!(plan.drop_until, 2);
        assert!(c.summary_envelope_bytes(&plan.source).unwrap() <= budget);
        assert_eq!(c.trigger_tokens, 150_000);
        assert!(serde_json::to_value(&c)
            .unwrap()
            .get("system_input_budget")
            .is_none());
    }

    /// Live regression (session 0678c11e): with the same model summarizing, a System
    /// budget smaller than the history started folds far below the trigger. The budget
    /// only caps a System summary; a same-model fold waits for the trigger.
    #[test]
    fn system_budget_does_not_trigger_same_model_folds() {
        let mut c = fixed_config();
        c.summarizer = Summarizer::SameModel;
        c.trigger_tokens = 150_000;
        c.tail_tokens = 40_000;
        c.summary_reserve_bytes = 300;
        let input = vec![
            user(&"old".repeat(500)),
            assistant("done"),
            user(&"recent".repeat(500)),
            assistant("done"),
            user("continue"),
        ];
        c.system_input_budget = Some(c.summary_envelope_bytes(&input[..2]).unwrap() + 100);
        assert!(plan_rolling(&input, 262144, &c).unwrap().is_none());
        // The same history folds early when the System model writes the summaries.
        c.summarizer = Summarizer::System;
        assert!(plan_rolling(&input, 262144, &c).unwrap().is_some());
    }

    #[test]
    fn system_budget_counts_json_escaping_and_manual_tool_boundaries() {
        let mut c = fixed_config();
        c.summary_reserve_bytes = 300;
        let input = vec![
            user("work"),
            call("one"),
            json!({"type":"function_call_output","call_id":"one","output":"\"\\".repeat(300)}),
            call("two"),
            json!({"type":"function_call_output","call_id":"two","output":"\"\\".repeat(300)}),
            user("continue"),
        ];
        let budget = c.summary_envelope_bytes(&input[..3]).unwrap();
        c.system_input_budget = Some(budget);
        let plan = plan_manual(&input, 262144, &c).unwrap().unwrap();
        assert_eq!(plan.drop_until, 3);
        assert!(c.summary_envelope_bytes(&plan.source).unwrap() <= budget);
        c.system_input_budget = Some(budget - 1);
        assert!(plan_manual(&input, 262144, &c).is_err());
    }

    #[test]
    fn manual_fold_waits_for_a_safe_completed_exchange() {
        let c = rolling_config();
        let input = vec![
            user("old request"),
            assistant("old answer"),
            user("current request"),
        ];
        assert!(plan_rolling(&input, 4096, &c).unwrap().is_none());
        let requested = plan_manual(&input, 4096, &c).unwrap().unwrap();
        assert_eq!(requested.drop_until, 2);
        assert_eq!(
            &apply_summary(&input, &requested, "prior answer").unwrap()[1..],
            &input[2..]
        );
        assert!(plan_manual(&[user("only request")], 4096, &c).is_err());
    }
    #[test]
    fn rolling_trigger_is_independent_of_byte_ceiling_and_keeps_tail() {
        let c = rolling_config();
        let input = vec![user(&"old".repeat(250)), assistant("done"), user("latest")];
        assert!(plan(&input, 4096, 300).unwrap().is_none());
        let p = plan_rolling(&input, 4096, &c).unwrap().unwrap();
        assert_eq!(p.drop_until, 2);
        let result = apply_summary(&input, &p, "remember original goal").unwrap();
        assert_eq!(&result[1..], &input[2..]);
        let mut raised = c.clone();
        raised.trigger_tokens = 500;
        assert!(plan_rolling(&input, 4096, &raised).unwrap().is_none());
    }
    #[test]
    fn measured_bytes_per_token_moves_the_trigger_and_stays_out_of_the_file() {
        let input = vec![user(&"old".repeat(250)), assistant("done"), user("latest")];
        let mut c = rolling_config();
        // 500 tokens are 2,000 bytes at the default 4 bytes per token: no fold yet.
        c.trigger_tokens = 500;
        assert!(plan_rolling(&input, 4096, &c).unwrap().is_none());
        // At a measured 1.5 bytes per token the same 500 tokens are 750 bytes.
        c.bytes_per_token = Some(1.5);
        assert!(plan_rolling(&input, 4096, &c).unwrap().is_some());
        c.bytes_per_token = Some(0.5);
        assert!(c.validate().is_err());
        // The ratio is per call: the policy file cannot set it.
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("context-compaction.json");
        let mut value = serde_json::to_value(Config::configured().unwrap()).unwrap();
        value["bytes_per_token"] = json!(2.0);
        std::fs::write(&path, serde_json::to_vec(&value).unwrap()).unwrap();
        assert_eq!(Config::read(&path).unwrap().bytes_per_token, None);
    }
    #[test]
    fn second_fold_adds_a_block_and_keeps_the_first_byte_identical() {
        let c = rolling_config();
        let input = vec![user(&"old".repeat(250)), assistant("done"), user("latest")];
        let p = plan_rolling(&input, 4096, &c).unwrap().unwrap();
        let mut first = apply_summary(&input, &p, "block one").unwrap();
        first.extend([assistant(&"aged".repeat(250)), user("newest")]);
        let p2 = plan_rolling(&first, 4096, &c).unwrap().unwrap();
        assert_eq!((p2.first, p2.kind), (1, PlanKind::Fold));
        // The block prompt covers only the items after the existing block.
        assert!(!c.prompt(&p2).unwrap().contains("block one"));
        let second = apply_summary(&first, &p2, "block two").unwrap();
        assert_eq!(second.len(), 3);
        assert_eq!(second[0], first[0]);
        assert!(second[1].to_string().contains("block two"));
        assert_eq!(second[2], user("newest"));
    }

    #[test]
    fn oversized_blocks_merge_the_oldest_and_keep_the_newest_two() {
        let mut c = rolling_config();
        c.merge_tokens = 100;
        let block = |text: &str| user(&format!("{}{text}", c.summary_prefix));
        let mut input = vec![
            block(&"a".repeat(200)),
            block(&"b".repeat(200)),
            block(&"c".repeat(200)),
            block(&"d".repeat(200)),
        ];
        input.extend([user(&"old".repeat(250)), assistant("done"), user("latest")]);
        let merge = plan_rolling(&input, 1 << 20, &c).unwrap().unwrap();
        assert_eq!(
            (merge.kind, merge.first, merge.drop_until),
            (PlanKind::Merge, 0, 2)
        );
        assert!(c.prompt(&merge).unwrap().contains(&"a".repeat(200)));
        let merged = apply_summary(&input, &merge, "a and b").unwrap();
        assert_eq!(merged.len(), input.len() - 1);
        assert_eq!(&merged[1..], &input[2..]);
        assert!(merged[0]["content"]
            .as_str()
            .unwrap()
            .starts_with(&c.summary_prefix));
        // Under the threshold, the next plan folds history after the blocks instead.
        c.merge_tokens = 1_000;
        let fold = plan_rolling(&merged, 1 << 20, &c).unwrap().unwrap();
        assert_eq!((fold.kind, fold.first), (PlanKind::Fold, 3));
    }

    #[test]
    fn a_fold_never_covers_only_earlier_blocks() {
        let c = rolling_config();
        let blocks = vec![
            user(&format!("{}{}", c.summary_prefix, "x".repeat(900))),
            user(&format!("{}{}", c.summary_prefix, "y".repeat(900))),
            user("latest"),
        ];
        // Too big to keep, but the only fold boundaries lie inside the blocks.
        assert!(!matches!(plan_rolling(&blocks, 4096, &c), Ok(Some(_))));
    }

    #[test]
    fn the_model_page_edits_only_the_agent_wide_settings() {
        let c = rolling_config();
        let mut thresholds = AgentThresholds::from_defaults(&c);
        // Saved thresholds without the switch keep folding when the cache is lost; per-model
        // values saved before they moved to the model rows, and the settings retired with the
        // slider card, are dropped.
        let saved: AgentThresholds = serde_json::from_value(json!({"trigger_tokens":150_000,
            "tail_tokens":30_000,"cache_timeout_minutes":5,"ceiling_tokens":200_000,
            "output_tokens":8_000,"summarizer":"system","merge_tokens":50_000,
            "max_source_bytes":4_000,"tool_result_preview_bytes":8_192,"fold_tasks_retained":1,
            "tail_floor_tokens":9_000}))
        .unwrap();
        assert!(saved.fold_when_cache_lost);
        assert_eq!(
            serde_json::to_value(&saved).unwrap(),
            json!({"tail_floor_tokens":9_000})
        );
        assert!(serde_json::from_value::<AgentThresholds>(json!({"unknown":1})).is_err());
        let settings = AgentCompaction {
            ceiling_tokens: Some(400_000),
            output_tokens: Some(64_000),
            summary_tokens: Some(6_000),
            merge_floor_tokens: Some(9_000),
            fold_when_cache_lost: false,
            ..AgentCompaction::default()
        };
        thresholds.set_agent_wide(&settings, &c);
        let stored = serde_json::to_value(&thresholds).unwrap();
        assert_eq!(stored["fold_when_cache_lost"], false);
        // The agent-wide ceiling and output keep their own stored names.
        assert_eq!(stored["agent_ceiling_tokens"], 400_000);
        assert_eq!(stored["agent_output_tokens"], 64_000);
        let wide = thresholds.agent_wide();
        assert_eq!(wide.summary_tokens, Some(6_000));
        assert_eq!(wide.ceiling_tokens, Some(400_000));
        assert_eq!(wide.merge_floor_tokens, Some(9_000));
        assert!(!wide.fold_when_cache_lost);
    }

    #[test]
    fn the_ceiling_is_never_below_the_trigger() {
        let mut c = rolling_config();
        // The live JSON sets a ceiling; an omitted one falls back to the trigger.
        c.ceiling_tokens = None;
        assert_eq!(c.ceiling(), c.trigger_tokens);
        c.ceiling_tokens = Some(c.trigger_tokens - 1);
        assert_eq!(c.ceiling(), c.trigger_tokens);
        c.ceiling_tokens = Some(c.trigger_tokens * 2);
        assert_eq!(c.at_ceiling().trigger_tokens, c.trigger_tokens * 2);
        let thresholds = AgentThresholds {
            tail_floor_tokens: Some(40),
            summary_tokens: Some(20),
            max_summary_bytes: Some(32_768),
            summary_reserve_bytes: Some(16_384),
            merge_floor_tokens: Some(4_000),
            min_fold_tokens: Some(4_000),
            ..AgentThresholds::from_defaults(&c)
        };
        // The running model's limits set the trigger, ceiling and output allowance.
        let limits = Limits {
            trigger_tokens: 200,
            ceiling_tokens: 8_306,
            output_tokens: 8_000,
            input_tokens: 306,
            fold_tokens: 300,
        };
        let applied = thresholds.apply(&c, Some(&limits)).unwrap();
        assert_eq!((applied.trigger_tokens, applied.ceiling()), (200, 300));
        assert_eq!(applied.output_tokens, Some(8_000));
        // The tail and merge shares are taken of the model's whole ceiling.
        assert_eq!(applied.model_ceiling_tokens, Some(8_306));
        // Without known limits the app file's stay; a tail that does not fit is refused.
        let unlimited = thresholds.apply(&c, None).unwrap();
        assert_eq!(unlimited.trigger_tokens, c.trigger_tokens);
        let tight = Limits {
            trigger_tokens: 50,
            ..limits
        };
        assert!(thresholds.apply(&c, Some(&tight)).is_err());
        assert!(thresholds.planning(&c).is_ok());
        assert_eq!(applied.summary_tokens, 20);
        assert_eq!(applied.max_summary_bytes, 32_768);
        assert_eq!(applied.summary_reserve_bytes, 16_384);
        assert_eq!(applied.merge_floor_tokens, 4_000);
        assert_eq!(applied.min_fold_tokens, 4_000);
        // A larger block limit with no reserve of its own keeps room for a whole block.
        let larger = AgentThresholds {
            max_summary_bytes: Some(80_000),
            summary_reserve_bytes: None,
            ..thresholds
        };
        assert_eq!(
            larger
                .apply(&c, Some(&limits))
                .unwrap()
                .summary_reserve_bytes,
            80_000
        );
    }

    #[test]
    fn a_background_plan_applies_after_new_items_are_appended() {
        let c = rolling_config();
        let input = vec![user(&"old".repeat(250)), assistant("done"), user("latest")];
        let plan = plan_trigger(&input, 4096, &c, 0).unwrap().unwrap();
        let mut grown = input.clone();
        grown.extend([assistant("more work"), user("another message")]);
        let applied = apply_summary(&grown, &plan, "old work").unwrap();
        assert_eq!(&applied[1..], &grown[plan.drop_until..]);
        // A rewritten prefix makes the stored plan stale.
        let mut rewritten = grown.clone();
        rewritten[1] = assistant("changed");
        assert!(apply_summary(&rewritten, &plan, "old work").is_err());
    }
    #[test]
    fn single_file_is_required_live_and_rejects_invalid_or_provider_fields() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("context-compaction.json");
        assert!(Config::read(&path).is_err());
        assert!(!path.exists());
        let mut config = Config::configured().unwrap();
        config.persist(&path).unwrap();
        config.summary_reserve_bytes = 20000;
        config.persist(&path).unwrap();
        assert_eq!(Config::read(&path).unwrap().summary_reserve_bytes, 20000);
        let mut value = serde_json::to_value(config).unwrap();
        value["provider"] = json!("not permitted");
        std::fs::write(&path, serde_json::to_vec(&value).unwrap()).unwrap();
        assert!(Config::read(&path).is_err());
        std::fs::write(&path, "{").unwrap();
        assert!(Config::read(&path).is_err());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "{");
    }
    #[test]
    fn snapshot_prompt_and_validation_limits_are_stable() {
        let mut c = rolling_config();
        let input = vec![user(&"old".repeat(250)), user("latest")];
        let p = plan_rolling(&input, 4096, &c).unwrap().unwrap();
        let prompt = c.prompt(&p).unwrap();
        assert!(prompt.contains("under 80 characters"));
        assert!(prompt.contains("Conversation JSON:"));
        c.summary_reserve_bytes = 1;
        // The plan captures its own immutable settings, not this later edit.
        assert!(apply_summary(&input, &p, "remember goal").is_ok());
        assert!(apply_summary(&input, &p, "").is_err());
        assert!(apply_summary(&input, &p, &"x".repeat(301)).is_err());
        c.max_source_bytes = 1;
        assert!(c.prompt(&p).is_err());
    }
    #[test]
    fn completed_exchange_remains_an_available_rolling_boundary() {
        let c = rolling_config();
        let input = vec![
            user(&"task".repeat(250)),
            call("first"),
            output("first"),
            call("last"),
            output("last"),
        ];
        let p = plan_rolling(&input, 4096, &c).unwrap().unwrap();
        assert_eq!(p.boundary, Boundary::CompletedToolExchange);
        let result = apply_summary(&input, &p, "completed first exchange").unwrap();
        assert_eq!(&result[1..], &input[p.drop_until..]);
    }

    #[test]
    fn cached_planner_matches_reference_with_unicode_and_append() {
        let mut config = rolling_config();
        config.tail_tokens = 100;
        let mut history = vec![user(&"é🌍".repeat(600)), assistant("done"), user("latest")];
        let mut state = crate::accounting::ContextAccounting::default();
        for _ in 0..3 {
            state.sync(&history).unwrap();
            let (sizes, characters) = state.measurements();
            let cached = plan_cached(&history, 4096, &config, sizes, characters)
                .unwrap()
                .unwrap();
            let reference = plan_rolling(&history, 4096, &config).unwrap().unwrap();
            assert_eq!(cached.drop_until, reference.drop_until);
            assert_eq!(cached.source_digest, reference.source_digest);
            let measured = state.measured_items;
            state.sync(&history).unwrap();
            assert_eq!(state.measured_items, measured);
            history.push(assistant("next"));
        }
    }
}

#[cfg(test)]
mod model_limit_regression {
    use super::*;
    #[test]
    fn summary_chunk_cap_does_not_replace_history_trigger() {
        let mut c = fixed_config();
        // Pin the cap this regression is about, independent of the live default.
        c.max_source_bytes = 262_144;
        c.system_input_budget = Some(3_688_000);
        let input = vec![
            json!({"role":"user","content":"x".repeat(270_000)}),
            json!({"role":"user","content":"continue"}),
        ];
        assert!(plan_rolling(&input, 4_194_304, &c).unwrap().is_none());
        c.trigger_tokens = 50_000;
        c.tail_tokens = 10_000;
        let plan = plan_rolling(&input, 4_194_304, &c);
        // A single oversized turn cannot be safely split; it must be reported rather than dropped.
        assert!(plan.is_err());
    }
}
