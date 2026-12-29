//! Server-wide model health probe worker: wakes due inactive models, sends one tiny real call
//! through the normal transport, applies the version-checked result and counts probe usage.
use super::{config, models::ModelRecords, ports::*, Runtime};
use crate::context::abilities::Catalog;
use crate::ports::*;
use serde_json::{json, Value};
use std::time::Duration;
use webagent_models::model_selection::Candidate;
use webagent_models::provider::ProviderSelection;

const TICK: Duration = Duration::from_secs(30);
const LEASE_SECONDS: u64 = 120;
const PROBE_LEASE_SECONDS: u64 = 90;
const PROBE_OUTPUT_TOKENS: usize = 16;
const PROBE_TIMEOUT: Duration = Duration::from_secs(60);
const PROBE_INSTRUCTIONS: &str = "Reply with ok. Do not call tools.";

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
            + NativePolicy
            + CredentialBindings<S>
            + super::native::NativeDispatch<S, C, B, H::Binding>,
    > Runtime<S, C, B, A, H, M, X>
{
    /// Probe due inactive models until the loop stops. A server-wide lease row lets only one
    /// worker process probe at a time.
    pub fn model_health_service(self) -> impl std::future::Future<Output = ()> + Send {
        async move {
            let app = self;
            let worker = format!("model-health-{}", uuid::Uuid::new_v4());
            loop {
                tokio::select! {
                    () = app.stop.cancelled() => break,
                    () = tokio::time::sleep(TICK) => {}
                }
                if let Err(error) = app.model_health_tick(&worker).await {
                    tracing::warn!(%error, "Model health probe pass failed");
                }
            }
        }
    }

    async fn model_health_tick(&self, worker: &str) -> anyhow::Result<()> {
        let at = crate::now();
        if !self
            .models()
            .acquire_probe_worker(worker, at, LEASE_SECONDS)
            .await?
        {
            return Ok(());
        }
        let targets: std::collections::BTreeMap<String, Candidate> =
            self.models().probe_targets().await?.into_iter().collect();
        // Manual checks first (Check now, and a probe after Clear). A failed manual check does
        // not move the automatic schedule, and its target is not probed twice in one tick.
        let mut handled = std::collections::BTreeSet::new();
        for target in self.models().due_probe_requests(at).await? {
            let Some(candidate) = targets.get(&target) else {
                self.models().take_probe_request(&target, at).await?;
                continue;
            };
            let record = self.models().model_health(&target).await?;
            if let Some(record) = record.as_ref().filter(|record| !record.active) {
                if !self
                    .models()
                    .claim_probe(
                        &target,
                        record.version,
                        worker,
                        at,
                        at.saturating_add(PROBE_LEASE_SECONDS),
                    )
                    .await?
                {
                    continue;
                }
            }
            if !self.models().take_probe_request(&target, at).await? {
                continue;
            }
            handled.insert(target.clone());
            let answer = self.probe_candidate(candidate).await;
            let now = crate::now();
            match answer {
                Ok(response) => {
                    if let Some(record) = record.filter(|record| !record.active) {
                        self.models()
                            .apply_probe_result(&target, record.version, true, true, now)
                            .await?;
                    }
                    self.record_probe_usage(candidate, &response).await;
                }
                Err(_) => {
                    if let Some(record) = record.filter(|record| !record.active) {
                        self.models()
                            .apply_probe_result(&target, record.version, false, true, now)
                            .await?;
                    } else {
                        self.models()
                            .record_model_failure(
                                &target,
                                webagent_models::health::HealthReason::Transient,
                            )
                            .await?;
                    }
                }
            }
        }
        for record in self.models().due_probes(at).await? {
            if handled.contains(&record.target) {
                continue;
            }
            // Only models still listed in a non-stopped agent's published roster are probed.
            let Some(candidate) = targets.get(&record.target) else {
                continue;
            };
            if !self
                .models()
                .claim_probe(
                    &record.target,
                    record.version,
                    worker,
                    at,
                    at.saturating_add(PROBE_LEASE_SECONDS),
                )
                .await?
            {
                continue;
            }
            let answer = self.probe_candidate(candidate).await;
            let now = crate::now();
            match answer {
                Ok(response) => {
                    self.models()
                        .apply_probe_result(&record.target, record.version, true, false, now)
                        .await?;
                    self.record_probe_usage(candidate, &response).await;
                }
                Err(error) => {
                    tracing::info!(target = %record.target, %error, "Model health probe failed");
                    self.models()
                        .apply_probe_result(&record.target, record.version, false, false, now)
                        .await?;
                }
            }
        }
        let synced = crate::now();
        if let Err(error) = self.store.records().sync_model_health_notices(synced).await {
            tracing::warn!(%error, "Model health notices not updated");
        }
        Ok(())
    }

    async fn record_probe_usage(&self, candidate: &Candidate, response: &Value) {
        let catalog = candidate.platform.is_some();
        let owner = (!catalog).then_some(candidate.connection_owner_id.as_str());
        let pool = ScopedStorage::application_pool(self.store.records());
        if let Err(error) = crate::usage_ledger::record_probe(pool, owner, catalog, response).await
        {
            tracing::warn!(%error, "Model health probe usage not recorded");
        }
    }

    /// One tiny real call through the normal transport, with no tools and a short output cap.
    async fn probe_candidate(&self, candidate: &Candidate) -> anyhow::Result<Value> {
        let selection = ProviderSelection {
            provider: candidate.transport.provider_id(),
            model: candidate.upstream_model.clone(),
        };
        let cancel = self.stop.child_token();
        let input = vec![json!({
            "role": "user",
            "content": "Model health check: reply with ok. Do not call tools."
        })];
        let prepared = crate::provider::CallDraft::new(
            &selection,
            input,
            Vec::new(),
            "model-health-probe",
            PROBE_INSTRUCTIONS,
        )
        .with_fresh_history()
        .with_output_cap(Some(PROBE_OUTPUT_TOKENS))
        .prepare(
            crate::ports::AgentMetadata::root(self.store.records()),
            &cancel,
        )
        .await?;
        let tokens = self.models().probe_tokens(candidate).await?;
        let ready = prepared.bind_credentials(&tokens, &cancel)?;
        let (sender, mut receiver) = tokio::sync::mpsc::channel::<String>(32);
        let drain = tokio::spawn(async move { while receiver.recv().await.is_some() {} });
        let result =
            tokio::time::timeout(PROBE_TIMEOUT, self.provider.dispatch(ready, sender, cancel))
                .await;
        let _ = drain.await;
        match result {
            Ok(inner) => inner,
            Err(_) => Err(anyhow::anyhow!("Model health probe timed out")),
        }
    }
}
