//! Engine fresh settings, component pause and save composition; Context owns retention/IO algorithms.
use crate::context::abilities::Catalog;
use crate::ports::*;
use crate::runtime::{config, models::ModelRecords, ports::*, Runtime};
use anyhow::Result;
use serde_json::{json, Value};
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
    pub async fn dedup_summary_source(&self, run: &Value, source: &[Value]) -> Result<Vec<Value>> {
        webagent_context::retention::dedup_summary_source(
            &crate::context::bridge::Journal {
                store: self.store.records(),
            },
            run,
            source,
        )
        .await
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
