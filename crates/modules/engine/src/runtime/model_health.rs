//! Server-wide model health probe worker: wakes due inactive models, sends one tiny real call
//! through the normal transport, applies the version-checked result and counts probe usage.
use super::{config, models::ModelRecords, ports::*, Runtime};
use crate::context::abilities::Catalog;
use crate::ports::*;
use futures_util::stream::{self, StreamExt};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};
use std::time::Duration;
use webagent_models::health::HealthRecord;
use webagent_models::model_selection::Candidate;
use webagent_models::provider::ProviderSelection;

const TICK: Duration = Duration::from_secs(30);
const LEASE_SECONDS: u64 = 120;
const PROBE_INSTRUCTIONS: &str = "Reply with ok. Do not call tools.";

/// One probe this tick will run: a manual request first, then automatic due targets.
struct PlannedProbe {
    target: String,
    candidate: Candidate,
    record: Option<HealthRecord>,
    manual: bool,
}

/// Run one async job per item, at most `parallel` at once. Each job owns its item, so work
/// such as claiming a target and applying a result happens as that job starts and finishes.
async fn run_parallel<T, R, F, Fut>(
    jobs: impl IntoIterator<Item = T>,
    parallel: usize,
    run: F,
) -> Vec<R>
where
    T: Send,
    R: Send,
    F: Fn(T) -> Fut + Sync,
    Fut: std::future::Future<Output = R> + Send,
{
    let run = &run;
    stream::iter(jobs)
        .map(|job| run(job))
        .buffer_unordered(parallel.max(1))
        .collect()
        .await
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
        let probe = webagent_models::health_settings::Settings::live().probe;
        let at = crate::now();
        let probe_lease = probe.timeout_seconds.saturating_add(30);
        let targets: BTreeMap<String, Candidate> =
            self.models().probe_targets().await?.into_iter().collect();
        // Manual checks first (Check now, and a probe after Clear). A failed manual check does
        // not move the automatic schedule, and its target is not probed twice in one tick.
        let mut handled = BTreeSet::new();
        let mut planned = Vec::new();
        for target in self.models().due_probe_requests(at).await? {
            let Some(candidate) = targets.get(&target) else {
                self.models().take_probe_request(&target, at).await?;
                continue;
            };
            let record = self.models().model_health(&target).await?;
            handled.insert(target.clone());
            planned.push(PlannedProbe {
                target,
                candidate: candidate.clone(),
                record,
                manual: true,
            });
        }
        for record in self.models().due_probes(at).await? {
            if handled.contains(&record.target) {
                continue;
            }
            // Only models still listed in a non-stopped agent's published roster are probed.
            let Some(candidate) = targets.get(&record.target) else {
                continue;
            };
            planned.push(PlannedProbe {
                target: record.target.clone(),
                candidate: candidate.clone(),
                record: Some(record),
                manual: false,
            });
        }
        // A target is claimed when its probe starts, inside the parallel job below. The worker
        // lease stays short and is renewed as each probe starts, so a restarted process can
        // take over without waiting for every planned round to end.
        let parallel = probe.parallel();
        let lease_at = crate::now();
        if !self
            .models()
            .acquire_probe_worker(worker, lease_at, LEASE_SECONDS)
            .await?
        {
            return Ok(());
        }
        let output_tokens = probe.output_limit();
        let timeout = probe.timeout();
        run_parallel(planned, parallel, |job| async move {
            let started = crate::now();
            match self
                .models()
                .acquire_probe_worker(worker, started, LEASE_SECONDS)
                .await
            {
                Ok(true) => {}
                Ok(false) => return,
                Err(error) => {
                    tracing::error!(target = %job.target, %error, "Model health worker lease not renewed");
                    return;
                }
            }
            let lease_until = started.saturating_add(probe_lease);
            if job.manual {
                if let Some(record) = job.record.as_ref().filter(|record| !record.active) {
                    match self
                        .models()
                        .claim_probe(&job.target, record.version, worker, started, lease_until)
                        .await
                    {
                        Ok(true) => {}
                        Ok(false) => return,
                        Err(error) => {
                            tracing::error!(target = %job.target, %error, "Model health probe not claimed");
                            return;
                        }
                    }
                }
                match self.models().take_probe_request(&job.target, started).await {
                    Ok(true) => {}
                    Ok(false) => return,
                    Err(error) => {
                        tracing::error!(target = %job.target, %error, "Model health probe request not taken");
                        return;
                    }
                }
            } else {
                let Some(record) = job.record.as_ref() else {
                    return;
                };
                match self
                    .models()
                    .claim_probe(&job.target, record.version, worker, started, lease_until)
                    .await
                {
                    Ok(true) => {}
                    Ok(false) => return,
                    Err(error) => {
                        tracing::error!(target = %job.target, %error, "Model health probe not claimed");
                        return;
                    }
                }
            }
            let answer = self
                .probe_candidate(&job.candidate, output_tokens, timeout)
                .await;
            let now = crate::now();
            match answer {
                Ok(response) => {
                    if let Some(record) = job.record.as_ref().filter(|record| !record.active) {
                        if let Err(error) = self
                            .models()
                            .apply_probe_result(&job.target, record.version, true, job.manual, now)
                            .await
                        {
                            tracing::error!(target = %job.target, %error, "Model health probe result not applied");
                        }
                    }
                    self.record_probe_usage(&job.candidate, &response).await;
                }
                Err(error) => {
                    if let Some(record) = job.record.as_ref().filter(|record| !record.active) {
                        if let Err(error) = self
                            .models()
                            .apply_probe_result(&job.target, record.version, false, job.manual, now)
                            .await
                        {
                            tracing::error!(target = %job.target, %error, "Model health probe result not applied");
                        }
                    } else {
                        if !job.manual {
                            tracing::info!(target = %job.target, %error, "Model health probe failed");
                        }
                        if let Err(error) = self
                            .models()
                            .record_model_failure(
                                &job.target,
                                webagent_models::health::HealthReason::Transient,
                            )
                            .await
                        {
                            tracing::error!(target = %job.target, %error, "Model health failure not recorded");
                        }
                    }
                }
            }
            if let Err(error) = self.store.records().sync_model_health_notices(crate::now()).await {
                tracing::warn!(%error, "Model health notices not updated");
            }
        })
        .await;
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

    /// One tiny real call through the normal transport, with no tools and the configured output
    /// cap and timeout.
    async fn probe_candidate(
        &self,
        candidate: &Candidate,
        output_tokens: usize,
        timeout: Duration,
    ) -> anyhow::Result<Value> {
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
        .with_output_cap(Some(output_tokens))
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
            tokio::time::timeout(timeout, self.provider.dispatch(ready, sender, cancel)).await;
        let _ = drain.await;
        match result {
            Ok(inner) => inner,
            Err(_) => Err(anyhow::anyhow!("Model health probe timed out")),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Arc;

    #[tokio::test]
    async fn probes_run_in_parallel_up_to_the_configured_cap() {
        let active = Arc::new(AtomicUsize::new(0));
        let peak = Arc::new(AtomicUsize::new(0));
        let results = run_parallel(0..6, 2, |index| {
            let active = active.clone();
            let peak = peak.clone();
            async move {
                let now = active.fetch_add(1, Ordering::SeqCst) + 1;
                peak.fetch_max(now, Ordering::SeqCst);
                tokio::task::yield_now().await;
                tokio::task::yield_now().await;
                active.fetch_sub(1, Ordering::SeqCst);
                (index, 1usize)
            }
        })
        .await;
        assert_eq!(results.len(), 6);
        let mut indices: Vec<usize> = results.iter().map(|(index, _)| *index).collect();
        indices.sort_unstable();
        assert_eq!(indices, (0..6).collect::<Vec<_>>());
        assert!(results.iter().all(|(_, value)| *value == 1));
        assert_eq!(peak.load(Ordering::SeqCst), 2);
    }
}
