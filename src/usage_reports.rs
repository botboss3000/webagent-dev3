//! The usage-reports module: linked into stable (`linked-context`) builds and run
//! as its own service process from the published engine catalog in dev
//! (`live-context`) builds. Callers pass only samples they have authorized.
use anyhow::Result;
use serde_json::Value;
use std::collections::HashMap;
use webagent_usage::{Sample, UsageReports};

#[cfg(feature = "linked-context")]
struct Handle(webagent_usage_reports::Reports);
#[cfg(feature = "linked-context")]
impl Handle {
    async fn open() -> Result<Self> {
        Ok(Self(webagent_usage_reports::Reports))
    }
    fn reports(&self) -> &impl UsageReports {
        &self.0
    }
    /// A linked module cannot go away.
    fn gone(&self) -> bool {
        false
    }
}

/// Holding the process keeps an admitted call on the generation it started on.
#[cfg(feature = "live-context")]
struct Handle(
    std::sync::Arc<webagent_module_service::Process>,
    webagent_usage::UsageReportsClient,
);
#[cfg(feature = "live-context")]
impl Handle {
    async fn open() -> Result<Self> {
        let process = crate::module_services::supervised("usage-reports")?
            .current()
            .await?;
        let client = webagent_usage::UsageReportsClient(process.peer().clone());
        Ok(Self(process, client))
    }
    fn reports(&self) -> &impl UsageReports {
        &self.1
    }
    /// Whether the process ended: its connection is lost.
    fn gone(&self) -> bool {
        self.0.peer().is_closed()
    }
}

/// One report, asked once more of a fresh process when the process ended during the call (a
/// release replaced it). Reports only compute from their arguments, so a repeat changes nothing.
macro_rules! report {
    ($method:ident($($argument:expr),*)) => {{
        let handle = Handle::open().await?;
        match handle.reports().$method($($argument),*).await {
            Err(_) if handle.gone() => {
                tracing::warn!("The usage reports process ended during a report; asking a new one");
                Handle::open().await?.reports().$method($($argument),*).await
            }
            answer => answer,
        }
    }};
}

pub(crate) async fn totals_after_resets(
    samples: &[Sample],
    resets: &HashMap<String, Value>,
    items: &[webagent_usage::TotalsItem],
) -> Result<Vec<Value>> {
    report!(totals_after_resets(samples, resets, items))
}
pub(crate) async fn analytics_after_resets(
    samples: &[Sample],
    resets: &HashMap<String, Value>,
    interval: &str,
    group_by: &str,
    labels: &HashMap<String, String>,
    now: i64,
) -> Result<Option<Value>> {
    report!(analytics_after_resets(
        samples, resets, interval, group_by, labels, now
    ))
}
pub(crate) async fn mark_reset(
    resets: &Value,
    kind: &str,
    model: &str,
    now: i64,
) -> Result<Option<Value>> {
    report!(mark_reset(resets, kind, model, now))
}
