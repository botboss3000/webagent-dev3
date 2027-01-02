//! Engine fresh settings, component pause and save composition; Context owns retention/IO algorithms.
use crate::context::abilities::Catalog;
use crate::ports::*;
use crate::runtime::{config, models::ModelRecords, ports::*, Runtime};
use anyhow::Result;
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
use webagent_abilities::{
    tool_definitions::{self, ToolDefinition},
    tool_retention::{trimmed_arguments, trimmed_output, OutputLevel},
};
pub use webagent_context::retention::*;
impl<
        S: ScopedStorage
            + ModelRecords
            + ChatEffects
            + AdmissionEffects
            + NotificationEffects
            + UsageEffects
            + RunObservation
            + RunPresentation
            + ToolJournal,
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
    // shortcut: keeps the root test wrapper's signature with the default size limit; fold into
    // `dedup_prepare_bounded` when that wrapper next changes.
    pub async fn dedup_prepare(
        &self,
        run: &mut Value,
        preview_bytes: usize,
        cancel: &tokio_util::sync::CancellationToken,
    ) -> Result<Vec<Value>> {
        let limit = webagent_context_contracts::context_compaction::DEFAULT_DEDUP_MAX_OUTPUT_BYTES;
        self.dedup_prepare_bounded(run, preview_bytes, limit, cancel)
            .await
    }
    pub async fn dedup_prepare_bounded(
        &self,
        run: &mut Value,
        preview_bytes: usize,
        dedup_max_bytes: usize,
        cancel: &tokio_util::sync::CancellationToken,
    ) -> Result<Vec<Value>> {
        let (projected, changed) = self
            .dedup_compute_bounded(run, preview_bytes, dedup_max_bytes, cancel)
            .await?;
        if changed {
            self.save(run).await?;
        }
        Ok(projected)
    }
    /// `dedup_prepare_bounded` without its save: the projected history and whether `run` was
    /// changed. Reads only (settings, template, journal, the context component), so a run step
    /// calls it without the gate and saves the changed run after taking the gate back.
    pub async fn dedup_compute_bounded(
        &self,
        run: &mut Value,
        preview_bytes: usize,
        dedup_max_bytes: usize,
        cancel: &tokio_util::sync::CancellationToken,
    ) -> Result<(Vec<Value>, bool)> {
        let _ = run["session_id"]
            .as_str()
            .ok_or_else(|| anyhow::anyhow!("Projection session missing"))?;
        let agent = run["agent_id"].as_str().unwrap_or("shared_default");
        let policy = dedup_policy(self.store.records(), agent).await?;
        let template = if policy.enabled {
            Some(dedup_template(crate::ports::AgentMetadata::root(
                self.store.records(),
            ))?)
        } else {
            None
        };
        let journal = crate::context::bridge::Journal {
            store: self.store.records(),
        };
        let (projected, changed) = webagent_context::retention::dedup_prepare(
            run,
            preview_bytes,
            dedup_max_bytes,
            crate::ports::AgentMetadata::root(self.store.records()),
            policy,
            template,
            self,
            &journal,
            &crate::context::bridge::Planner,
            cancel,
        )
        .await?;
        Ok((projected, changed))
    }
    pub async fn pause_dedup(&self, run: &mut Value, error: &anyhow::Error) -> Result<()> {
        let app = self;
        if app.end_too_large(run, error).await? {
            return Ok(());
        }
        if !crate::components::available(crate::ports::AgentMetadata::root(app.store.records())) {
            return app.component_pause(run).await;
        }
        run["status"] = json!("paused");
        run["component_pause"] = Value::Null;
        run["error"] = json!(format!("Tool result context paused: {error}"));
        // A repeated model tool call id is named for operators only (long chat fault, 12-02).
        let detail = error
            .downcast_ref::<webagent_context::retention::AmbiguousCallIdentity>()
            .and_then(webagent_context::retention::AmbiguousCallIdentity::operator_detail)
            .map(|detail| format!("Tool result context paused: {detail}"));
        crate::runtime::failure::set_operator_detail(run, detail);
        app.save(run).await
    }
    /// What a summary call reads: each call as far as its tool's `record` says it is worth.
    pub async fn dedup_summary_source(&self, run: &Value, source: &[Value]) -> Result<Vec<Value>> {
        let levels = SummaryLevels::of(run, source);
        let mut full = webagent_context::retention::dedup_summary_source(
            &crate::context::bridge::Journal {
                store: self.store.records(),
            },
            run,
            source,
            &levels.as_sent,
        )
        .await?;
        levels.trim(&mut full);
        Ok(full)
    }
    pub async fn dedup_config_fingerprint(&self, agent: &str, sid: &str) -> Result<String> {
        let app = self;
        let policy = dedup_policy(app.store.records(), agent).await?;
        let template = if policy.enabled {
            Some(dedup_template(crate::ports::AgentMetadata::root(
                app.store.records(),
            ))?)
        } else {
            None
        };
        let settings = app.ability_settings(sid).await?;
        Ok(crate::digest(&json!([
            policy,
            template,
            settings["tool_result_deduplication"]
        ])))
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
            + RunPresentation
            + ToolJournal,
        C: config::SchemaCatalog,
        B: Catalog,
        A: crate::runtime::actions::Actions<S> + Clone + PartialEq,
        H: ChatAuthority<S>,
        M: ModuleBindings<S>,
        X: AgentPolicy<S>
            + NativePolicy
            + CredentialBindings<S>
            + crate::runtime::native::NativeDispatch<S, C, B, H::Binding>,
    > webagent_context::ports::DedupSettings for Runtime<S, C, B, A, H, M, X>
{
    fn dedup_settings<'a>(
        &'a self,
        sid: &'a str,
    ) -> impl std::future::Future<Output = Result<Value>> + Send + 'a {
        async move { self.ability_settings(sid).await }
    }
}

/// How much of each tool call a summary is written from, by its tool's `record` and `retention`:
/// a lookup stays as the conversation carries it (a long result as its preview), a command's long
/// text is cut to its last lines, and everything else is read whole.
struct SummaryLevels {
    /// Calls whose stored original is not read back.
    as_sent: HashSet<String>,
    trimmed: HashMap<String, &'static ToolDefinition>,
}

impl SummaryLevels {
    fn of(run: &Value, source: &[Value]) -> Self {
        // Evidence of an unsettled improvement report is read whole, like a ledgered call.
        let evidence: HashSet<&str> = run["improvement_retained"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .collect();
        let mut levels = Self {
            as_sent: HashSet::new(),
            trimmed: HashMap::new(),
        };
        for item in source.iter().filter(|item| item["type"] == "function_call") {
            let (Some(id), Some(tool)) = (
                item["call_id"].as_str(),
                item["name"].as_str().and_then(tool_definitions::get),
            ) else {
                continue;
            };
            if evidence.contains(id) || tool.retention.keeps_everything() {
                continue;
            }
            let lookup = match tool.retention.output {
                OutputLevel::Disposable => true,
                // A log without a tail would lose its long text, so its preview stays.
                OutputLevel::Log => tool.retention.tail_lines.is_none(),
                OutputLevel::Record => false,
            };
            if lookup {
                levels.as_sent.insert(id.to_owned());
            }
            levels.trimmed.insert(id.to_owned(), tool);
        }
        levels
    }

    fn trim(&self, source: &mut [Value]) {
        for item in source {
            let Some(id) = item["call_id"].as_str() else {
                continue;
            };
            let Some(tool) = self.trimmed.get(id) else {
                continue;
            };
            let replaced = match item["type"].as_str() {
                Some("function_call") => {
                    trimmed_arguments(&tool.retention, &item["arguments"]).map(|v| ("arguments", v))
                }
                Some("function_call_output") if !self.as_sent.contains(id) => {
                    trimmed_output(&tool.retention, tool.retention.output, &item["output"])
                        .map(|v| ("output", v))
                }
                _ => None,
            };
            if let Some((field, value)) = replaced {
                item[field] = value;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn call(id: &str, name: &str, arguments: Value) -> Value {
        json!({"type":"function_call","call_id":id,"name":name,"arguments":arguments.to_string()})
    }

    fn output(id: &str) -> Value {
        let text: Vec<String> = (0..2_000).map(|line| format!("line {line}")).collect();
        json!({"type":"function_call_output","call_id":id,
            "output":json!({"status":"success","output":text.join("\n")}).to_string()})
    }

    /// The tool's `record` decides what the summary reads: lookups as sent, commands by their
    /// end, a written file without its content, and evidence or an unclassified tool whole.
    #[test]
    fn a_summary_reads_each_call_by_its_tools_record() {
        let source = [
            call("read", "file_read", json!({"path":"a"})),
            output("read"),
            call("shell", "shell", json!({"command":"make"})),
            output("shell"),
            call(
                "write",
                "file_write",
                json!({"path":"a","content":"z".repeat(900)}),
            ),
            call("evidence", "shell", json!({"command":"make"})),
            output("evidence"),
            call("other", "not_a_tool", json!({})),
            output("other"),
        ];
        let levels = SummaryLevels::of(&json!({"improvement_retained":["evidence"]}), &source);
        assert_eq!(levels.as_sent, HashSet::from(["read".to_owned()]));
        let mut trimmed = source.to_vec();
        levels.trim(&mut trimmed);
        for whole in [0, 1, 2, 5, 6, 7, 8] {
            assert_eq!(trimmed[whole], source[whole], "{whole}");
        }
        let shell = trimmed[3]["output"].as_str().unwrap();
        assert!(shell.contains("line 1999") && !shell.contains("line 1000"));
        let written = trimmed[4]["arguments"].as_str().unwrap();
        assert!(written.contains("\"path\":\"a\"") && !written.contains("zzz"));
    }
}
