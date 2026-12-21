//! The engine's run observation port. The core has no observer of its own: an optional plugin
//! (the diagnostics package) registers one plain function at startup. It is called once per
//! committed run save, a path that has just written to the database; unset, it does nothing.
use crate::Store;
use serde_json::Value;
use std::sync::OnceLock;

/// The observer's signature: the current call's store, the saved run, the save kind and
/// whether it was a recovery (override) save.
pub type RunObserver = fn(&Store, &Value, &str, bool);

static OBSERVER: OnceLock<RunObserver> = OnceLock::new();

/// Register the run observer once at startup; a second registration is ignored.
pub fn set_run_observer(observer: RunObserver) {
    let _ = OBSERVER.set(observer);
}

impl webagent_engine::runtime::ports::RunObservation for Store {
    fn committed(&self, run: &Value, kind: &str, override_save: bool) {
        if let Some(observer) = OBSERVER.get() {
            observer(self, run, kind, override_save);
        }
    }
}
