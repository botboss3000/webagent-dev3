//! Run recovery and scheduling stay in Rust; the worker only executes authorized tools.
use super::*;
mod run;
#[cfg(test)]
pub(crate) use run::execute_run;
/// Stage explicit selection effects before clearing pending call identity; the host Store commits them with the canonical tool result.
pub(super) fn append_tool(run: &mut Value, result: &Value) -> Result<()> {
    crate::engine_runtime::Engine::append_tool(run, result)
}

mod recovery;
#[cfg(test)]
pub(crate) use recovery::{attach_external_build_result, reconcile_late_tool_result};
pub(crate) use recovery::{every_user_id, recover, scanned_user_ids, user_app};
mod scheduler;
pub(crate) mod watchdog;
#[cfg(test)]
pub(crate) use scheduler::requeue_auto_approval;
#[cfg(test)]
pub(crate) use scheduler::scheduler;
pub(crate) use scheduler::scheduler_with_progress;
// Follow one claimed run through the fixed workflow. At the relevant
// checkpoints, reread access and policy so earlier permission cannot linger.
