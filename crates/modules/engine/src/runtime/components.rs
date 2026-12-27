//! Component withdrawal/restore decisions stay with Engine run state.
use super::{config, models::ModelRecords, ports::*, Runtime};
use crate::components::*;
use crate::context::abilities::Catalog;
use crate::ports::*;
use anyhow::Result;
use serde_json::{json, Value};
use std::sync::atomic::{AtomicU64, Ordering};

/// Component pauses saved by this process. Paused runs are not in the scan's "work now", so
/// the scheduler sweeps the accounts that paused one (see [`take_paused`]) after this moves
/// (and once components are back).
pub static COMPONENT_PAUSES: AtomicU64 = AtomicU64::new(0);
/// C9: the accounts in which this process paused a run for a component, saved before
/// [`COMPONENT_PAUSES`] moves. After the start-up sweep the scheduler restores only these, so a
/// component outage no longer opens every account. Losing the list loses nothing: it lives
/// as long as the process, and a new loop process sweeps every account once at start.
static PAUSED_ACCOUNTS: std::sync::Mutex<std::collections::BTreeSet<(std::path::PathBuf, String)>> =
    std::sync::Mutex::new(std::collections::BTreeSet::new());

/// Remember that `user` (of the installation whose control folder is `control`) holds a
/// component-paused run, or one to offer again.
pub(super) fn note_paused(control: &std::path::Path, user: &str) {
    PAUSED_ACCOUNTS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .insert((control.to_path_buf(), user.to_owned()));
}

/// The accounts of `control` noted since the last call, taking them off the list.
pub(super) fn take_paused(control: &std::path::Path) -> Vec<String> {
    let mut noted = PAUSED_ACCOUNTS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let mine: Vec<_> = noted
        .iter()
        .filter(|(dir, _)| dir == control)
        .cloned()
        .collect();
    mine.into_iter()
        .map(|entry| {
            noted.remove(&entry);
            entry.1
        })
        .collect()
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
    /// End a run whose own request is larger than an engine component accepts; false for any other
    /// error. Pausing it as a component outage resumed and failed it again without end (#782).
    pub async fn end_too_large(&self, run: &mut Value, error: &anyhow::Error) -> Result<bool> {
        if !crate::components::request_too_large(error) {
            return Ok(false);
        }
        run["status"] = json!("failed");
        run["component_pause"] = Value::Null;
        run["error"] = json!("This run holds more data than one step can process, so it ended. Start a new chat for the rest of the work.");
        self.save(run).await?;
        Ok(true)
    }
    pub async fn component_pause(&self, run: &mut Value) -> Result<()> {
        let app = self;
        let component = run["component_pause"]["component"]
            .as_str()
            .filter(|id| working_component(id))
            .map(str::to_owned)
            .unwrap_or_else(|| {
                WORKING_COMPONENTS
                    .into_iter()
                    .find(|id| {
                        !component_available(
                            crate::ports::AgentMetadata::root(app.store.records()),
                            id,
                        )
                    })
                    .map(str::to_owned)
                    // An expired cooldown no longer shows which component failed; the recorded failure does.
                    .or_else(|| {
                        last_failure()
                            .map(|(id, _)| id)
                            .filter(|id| working_component(id))
                    })
                    .unwrap_or_else(|| CONTEXT.to_owned())
            });
        let cause = last_failure()
            .filter(|(id, _)| *id == component)
            .map(|(_, cause)| cause);
        run["status"] = json!("paused");
        run["component_pause"] = json!({"component":component,"version":1});
        // Name the recorded cause so the pause is diagnosable from the run itself.
        run["error"]=json!(match cause{
  Some(cause)=>format!("Required engine component {component} unavailable ({cause}); work resumes when the component is restored"),
  None=>"Required engine component unavailable; work resumes when the component is restored".to_owned()});
        let saved = app.save(run).await;
        note_paused(
            &app.control_dir,
            crate::ports::Records::current_user_id(app.store.records()),
        );
        COMPONENT_PAUSES.fetch_add(1, Ordering::AcqRel);
        saved
    }
    pub async fn component_restore(&self, id: &str) -> Result<()> {
        let app = self;
        if !available(crate::ports::AgentMetadata::root(app.store.records()))
            || app.shutoff().await?
            || app.active.lock().await.contains_key(id)
        {
            return Ok(());
        }
        // A paused run the saved record shows is not a component pause is read once per
        // revision: every save raises `run_revision`, so a changed run is read again.
        let account = crate::ports::Records::current_user_id(app.store.records()).to_owned();
        let revision = app.store.run_view_revision(id).await.ok().flatten();
        if revision.is_some() && not_retained::known(&account, id, revision) {
            return Ok(());
        }
        let mut run = app.run(id).await?;
        if !retained_pause(&run) {
            if revision.is_some() {
                not_retained::remember(&account, id, revision);
            }
            return Ok(());
        }
        if !app
            .chat
            .participation_allows_run(app.store.records(), &run)
            .await?
            || !app.run_model_grant(&run).await?
        {
            run["status"] = json!("stopped");
            run["component_pause"] = Value::Null;
            run["error"] = json!("Access changed while engine component was unavailable");
        } else {
            run["status"] = json!("queued");
            run["component_pause"] = Value::Null;
            run["error"] = Value::Null;
            // Admission-lock R6: the slot first, then the run as going. A failure leaves the
            // run paused; the next restoration pass tries again.
            crate::send_future(crate::ports::AdmissionEffects::retake_requester_slot(
                app.store.records(),
                &run,
            ))
            .await?;
        }
        app.save(&mut run).await?;
        crate::wake::notify_account(
            &app.control_dir,
            crate::ports::Records::current_user_id(app.store.records()),
            crate::wake::Kind::Run,
        )
        .await;
        Ok(())
    }
}

#[cfg(test)]
mod paused_account_tests {
    #[test]
    fn noted_accounts_are_taken_once_per_installation_and_can_be_noted_again() {
        let here = std::path::Path::new("/c9-test/control-a");
        let there = std::path::Path::new("/c9-test/control-b");
        super::note_paused(here, "a");
        super::note_paused(here, "b");
        super::note_paused(here, "a");
        super::note_paused(there, "a");
        assert_eq!(super::take_paused(here), ["a", "b"]);
        assert!(super::take_paused(here).is_empty(), "taken once");
        // Another installation's accounts are its own.
        assert_eq!(super::take_paused(there), ["a"]);
        // An account a sweep could not finish is noted again and taken by the next sweep.
        super::note_paused(here, "b");
        assert_eq!(super::take_paused(here), ["b"]);
    }
}

/// Paused runs whose saved record is not a component pause, per loop process, as
/// (account, run) -> the run revision they were read at. Holds no access, permission or tool
/// state: only the outcome of [`retained_pause`] on the saved run. Bounded; a restart loses it
/// and costs one more read per run.
pub mod not_retained {
    use std::collections::HashMap;
    use std::sync::Mutex;

    const LIMIT: usize = 10_000;
    static KNOWN: Mutex<Option<HashMap<(String, String), Option<u64>>>> = Mutex::new(None);

    pub fn known(account: &str, id: &str, revision: Option<u64>) -> bool {
        let known = KNOWN.lock().unwrap_or_else(|e| e.into_inner());
        known
            .as_ref()
            .and_then(|map| map.get(&(account.to_owned(), id.to_owned())))
            == Some(&revision)
    }

    pub(crate) fn remember(account: &str, id: &str, revision: Option<u64>) {
        let mut known = KNOWN.lock().unwrap_or_else(|e| e.into_inner());
        let map = known.get_or_insert_with(HashMap::new);
        if map.len() >= LIMIT {
            map.clear();
        }
        map.insert((account.to_owned(), id.to_owned()), revision);
    }

    /// Keep only the account's runs still listed as paused.
    pub fn retain(account: &str, paused: &std::collections::HashSet<&str>) {
        let mut known = KNOWN.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(map) = known.as_mut() {
            map.retain(|(owner, id), _| owner != account || paused.contains(id.as_str()));
        }
    }
}
