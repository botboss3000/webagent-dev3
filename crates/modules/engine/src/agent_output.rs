//! How the agent's own output reaches the user and the model, read live from
//! `config/chat/agent-output.json`: the publish tool, the near-duplicate threshold,
//! the private/published history labels and the publish hints after milestone results.
use anyhow::{bail, Result};
use serde::Deserialize;
use std::collections::BTreeMap;

/// Live file holding the agent output settings (`live-files.json`).
pub const FILE: &str = "config/chat/agent-output.json";
/// The only publish tool the engine implements; the file must name it.
pub const PUBLISH_TOOL: &str = "publish_main_message";

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AgentOutput {
    #[serde(default, rename = "_instructions")]
    _instructions: Option<String>,
    pub publish_tool: PublishTool,
    pub near_duplicate: NearDuplicate,
    pub history_labels: HistoryLabels,
    pub publish_hints: PublishHints,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PublishTool {
    pub name: String,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NearDuplicate {
    /// Share of distinct words a final reply must share with a kept published message
    /// before the reply's copy is dropped; 0 turns the check off.
    pub threshold: f64,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HistoryLabels {
    pub enabled: bool,
    pub private: String,
    pub published: String,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PublishHints {
    pub enabled: bool,
    /// `{event}` becomes the rule's name and `{tool}` the publish tool.
    pub text: String,
    pub rules: BTreeMap<String, HintRule>,
}

/// One milestone: a result of `tool` whose `field` (a dotted path) holds one of `values`.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HintRule {
    pub tool: String,
    pub field: String,
    pub values: Vec<String>,
}

impl AgentOutput {
    /// Reject a file the runtime could misread.
    pub fn validate(&self) -> Result<()> {
        if self.publish_tool.name != PUBLISH_TOOL {
            bail!("publish_tool.name must be {PUBLISH_TOOL}");
        }
        if !(0.0..=1.0).contains(&self.near_duplicate.threshold) {
            bail!("near_duplicate.threshold must be 0 to 1");
        }
        let label_ok = |text: &str| {
            !text.trim().is_empty()
                && text.chars().count() <= 64
                && !text.chars().any(char::is_control)
        };
        if !label_ok(&self.history_labels.private) || !label_ok(&self.history_labels.published) {
            bail!("history labels must be 1 to 64 characters on one line");
        }
        let hints = &self.publish_hints;
        if hints.text.trim().is_empty() || hints.text.chars().count() > 300 {
            bail!("publish_hints.text must be 1 to 300 characters");
        }
        if hints.rules.len() > 32 {
            bail!("publish_hints.rules allows at most 32 rules");
        }
        for (event, rule) in &hints.rules {
            if event.trim().is_empty()
                || event.len() > 80
                || rule.tool.is_empty()
                || rule.field.is_empty()
                || rule.values.is_empty()
                || rule.values.len() > 16
            {
                bail!("publish hint rule '{event}' is invalid");
            }
        }
        Ok(())
    }

    /// The hint line for the first rule `result` of `tool` matches, if hints are on.
    pub fn matching_hint(&self, tool: &str, result: &serde_json::Value) -> Option<String> {
        if !self.publish_hints.enabled {
            return None;
        }
        self.publish_hints
            .rules
            .iter()
            .find(|(_, rule)| {
                rule.tool == tool
                    && rule
                        .field
                        .split('.')
                        .try_fold(result, |value, key| value.get(key))
                        .and_then(serde_json::Value::as_str)
                        .is_some_and(|value| rule.values.iter().any(|v| v == value))
            })
            .map(|(event, _)| self.hint(event) + &subject(result))
    }

    /// The hint line for `event`, with the event and publish tool filled in.
    pub fn hint(&self, event: &str) -> String {
        self.publish_hints
            .text
            .replace("{event}", event)
            .replace("{tool}", &self.publish_tool.name)
    }
}

/// Names the job and broker task a milestone result reports on, so the hint says which one
/// ended. A notice record's top-level `task_id` is its background call, never the task.
fn subject(result: &serde_json::Value) -> String {
    let field = |keys: &[&str]| {
        keys.iter().find_map(|key| {
            let top = (*key != "task_id").then(|| result[*key].as_str()).flatten();
            top.or_else(|| result["output"][*key].as_str())
                .map(|value| {
                    value
                        .chars()
                        .filter(|c| !c.is_control())
                        .take(80)
                        .collect::<String>()
                })
                .filter(|value| !value.is_empty())
        })
    };
    let parts: Vec<String> = [
        field(&["job_id"]).map(|job| format!("job {job}")),
        field(&["broker_task_id", "task_id", "task"]).map(|task| format!("task {task}")),
    ]
    .into_iter()
    .flatten()
    .collect();
    if parts.is_empty() {
        String::new()
    } else {
        format!(" ({})", parts.join(", "))
    }
}

/// The live file's validated settings. The shared live-file cache checks the file with one
/// `stat` per use and parses it again only after it changes; a broken edit keeps serving
/// the last good version.
pub fn read() -> Result<AgentOutput> {
    webagent_configuration::live::parsed(FILE, 64 * 1024, parse_bytes)
}

fn parse_bytes(bytes: &[u8]) -> Result<AgentOutput> {
    parse(std::str::from_utf8(bytes)?)
}

fn parse(text: &str) -> Result<AgentOutput> {
    let config: AgentOutput = serde_json::from_str(text)?;
    config.validate()?;
    Ok(config)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shipped() -> String {
        std::fs::read_to_string(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../../..")
                .join(FILE),
        )
        .unwrap()
    }

    /// The shipped file is live and may be changed on the server: tests of the hints use a
    /// fixed text and fixed rules.
    fn with_fixed_hints() -> AgentOutput {
        let rule = |tool: &str, field: &str, values: &[&str]| HintRule {
            tool: tool.into(),
            field: field.into(),
            values: values.iter().map(|value| (*value).to_owned()).collect(),
        };
        let mut config = parse(&shipped()).unwrap();
        config.publish_hints = PublishHints {
            enabled: true,
            text: "Milestone: {event}. Publish it with {tool}.".into(),
            rules: BTreeMap::from([
                (
                    "build_work job ended".to_owned(),
                    rule(
                        "build_work",
                        "status",
                        &["completed", "failed", "cancelled"],
                    ),
                ),
                (
                    "host_admin request finished".to_owned(),
                    rule("host_admin", "output.state", &["done", "failed", "denied"]),
                ),
            ]),
        };
        config
    }

    #[test]
    fn the_shipped_agent_output_file_is_valid() {
        let config = parse(&shipped()).unwrap();
        assert_eq!(config.publish_tool.name, PUBLISH_TOOL);
        assert_eq!(
            config.hint("x"),
            config
                .publish_hints
                .text
                .replace("{event}", "x")
                .replace("{tool}", PUBLISH_TOOL)
        );
    }

    #[test]
    fn a_milestone_result_gets_one_hint_and_others_none() {
        let config = with_fixed_hints();
        let done = serde_json::json!({"status":"ok","output":{"state":"done"}});
        let hint = config.matching_hint("host_admin", &done).unwrap();
        assert!(hint.contains("host_admin request finished") && hint.contains(PUBLISH_TOOL));
        let pending = serde_json::json!({"status":"ok","output":{"state":"pending"}});
        assert!(config.matching_hint("host_admin", &pending).is_none());
        assert!(config.matching_hint("file_read", &done).is_none());
    }

    #[test]
    fn a_build_milestone_hint_names_its_job_and_task() {
        let mut config = with_fixed_hints();
        config.publish_hints.rules.insert(
            "build_work check failed".into(),
            HintRule {
                tool: "build_work".into(),
                field: "status".into(),
                values: vec!["failed".into()],
            },
        );
        let notice = serde_json::json!({"status":"failed","job_id":"j-123","task":"my-task"});
        let hint = config.matching_hint("build_work", &notice).unwrap();
        assert!(
            hint.contains("job j-123") && hint.contains("task my-task"),
            "{hint}"
        );
        let nested =
            serde_json::json!({"status":"failed","output":{"job_id":"j-9","broker_task_id":"t-9"}});
        let hint = config.matching_hint("build_work", &nested).unwrap();
        assert!(
            hint.contains("job j-9") && hint.contains("task t-9"),
            "{hint}"
        );
        assert!(!hint.contains('\n'));
    }

    #[test]
    fn a_build_end_notice_names_the_broker_task_not_the_background_call() {
        let config = with_fixed_hints();
        for status in ["completed", "failed", "cancelled"] {
            let notice = serde_json::json!({"source":"build","title":"Broker check python_test",
                "status":status,"job_id":"j-1","task":"my-task","task_id":"bg_abc"});
            let hint = config.matching_hint("build_work", &notice).unwrap();
            assert!(
                hint.contains("task my-task") && !hint.contains("bg_abc"),
                "{hint}"
            );
            assert!(!hint.contains("release"), "{hint}");
        }
    }

    #[test]
    fn agent_output_rejects_another_tool_or_an_out_of_range_threshold() {
        let mut value: serde_json::Value = serde_json::from_str(&shipped()).unwrap();
        value["publish_tool"]["name"] = "other".into();
        assert!(parse(&value.to_string()).is_err());
        let mut value: serde_json::Value = serde_json::from_str(&shipped()).unwrap();
        value["near_duplicate"]["threshold"] = 1.5.into();
        assert!(parse(&value.to_string()).is_err());
    }
}
