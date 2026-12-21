//! The engine's run observation port. The core has no observer of its own: an optional plugin
//! (the diagnostics package) registers one plain function at startup. It is called once per
//! committed run save, a path that has just written to the database; unset, it does nothing.
use crate::store::StoreExt;
use crate::Store;
use serde_json::Value;
use std::sync::OnceLock;
use webagent_engine::runtime::ports::RunObservation;

/// The observer's signature: the current call's store, the saved run, the save kind and
/// whether it was a recovery (override) save.
pub type RunObserver = fn(&Store, &Value, &str, bool);

static OBSERVER: OnceLock<RunObserver> = OnceLock::new();

/// Register the run observer once at startup; a second registration is ignored.
pub fn set_run_observer(observer: RunObserver) {
    let _ = OBSERVER.set(observer);
}

impl RunObservation for Store {
    fn committed(&self, run: &Value, kind: &str, override_save: bool) {
        if let Some(observer) = OBSERVER.get() {
            observer(self, run, kind, override_save);
        }
    }
}

/// A run save that tells the registered observer (diagnostics) about a committed, advancing write.
/// Observe only successful, advancing user transactions; diagnostics never participate in authority.
#[allow(async_fn_in_trait)]
pub trait ObservedRunSave {
    async fn save_run_observed(
        &self,
        run: &mut serde_json::Value,
        kind: &str,
        payload: &serde_json::Value,
    ) -> anyhow::Result<()>;
    async fn save_run_override_observed(
        &self,
        run: &mut serde_json::Value,
        kind: &str,
        payload: &serde_json::Value,
    ) -> anyhow::Result<()>;
}
impl ObservedRunSave for Store {
    async fn save_run_observed(
        &self,
        run: &mut serde_json::Value,
        kind: &str,
        payload: &serde_json::Value,
    ) -> anyhow::Result<()> {
        let before = run["run_revision"].clone();
        self.save_run(run, kind, payload).await?;
        if run["run_revision"] != before {
            RunObservation::committed(self, run, kind, false);
        }
        Ok(())
    }
    async fn save_run_override_observed(
        &self,
        run: &mut serde_json::Value,
        kind: &str,
        payload: &serde_json::Value,
    ) -> anyhow::Result<()> {
        let before = run["run_revision"].clone();
        self.save_run_override(run, kind, payload).await?;
        if run["run_revision"] != before {
            RunObservation::committed(self, run, kind, true);
        }
        Ok(())
    }
}
