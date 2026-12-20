//! W1 part B: a tool call that a loop restart cut off is asked of the tool worker, which
//! keeps each job's outcome, instead of being reported "outcome unknown". Restart recovery
//! marks the call ([`mark`]); the run's next step asks the worker ([`Runtime::resume_cut_off`])
//! outside the loop gate and records the answer like the call's own result. A resume never
//! runs anything, so no tool, critical or not, runs a second time.
use super::ports::{
    AgentPolicy, ChatAuthority, ContextDiagnostics, CredentialBindings, FollowupQueue,
    InstallationAccess, MainGuidance, ModelDiagnostics, ModuleBindings, NativePolicy, PromptSlots,
    ProviderUsage, RunObservation, RunPresentation, ScopedStorage, SkillSources, StartupPolicy,
};
use super::{config, models::ModelRecords, Runtime};
use crate::context::abilities::Catalog;
use crate::ports::{AdmissionEffects, ChatEffects, NotificationEffects, ToolJournal, UsageEffects};
use crate::status;
use crate::tools::{self, execution::ActionCatalog};
use anyhow::Result;
use serde_json::{json, Value};
use std::ops::ControlFlow;
use tokio_util::sync::CancellationToken;

/// The writes whose result is exactly the reply of their one worker call of the same name
/// (the engine's worker tools). Reads are run again after a restart instead; other tools
/// add effects or post-process around their worker calls, so they keep today's outcome.
const RESUMABLE: [&str; 14] = [
    "file_write",
    "file_edit",
    "checkout_edit",
    "workspace_seed",
    "source_patch",
    "shell",
    "python",
    "git_tool",
    "resolve_conflict",
    "commit_and_push",
    "terminal_open",
    "terminal_send",
    "terminal_wait",
    "terminal_close",
];

/// Restart recovery: marks the run's cut-off single write for a resume when the worker can
/// answer for it (a resumable write dispatched with a saved job id, never an action-ledger
/// tool) and returns whether it did. Parallel batch items keep today's outcome.
pub fn mark<A: ActionCatalog>(run: &mut Value) -> bool {
    let pending = &run["pending"];
    let name = pending["name"].as_str().unwrap_or("");
    let resumable = pending["state"] == "executing"
        && RESUMABLE.contains(&name)
        && !A::is_read(name)
        && !A::supported(name)
        && pending["job_id"]
            .as_str()
            .is_some_and(|id| uuid::Uuid::parse_str(id).is_ok());
    if resumable {
        run["pending"]["resume"] = json!(true);
    }
    resumable
}

/// Whether the run's pending call waits for a resume ([`mark`]).
#[must_use]
pub fn marked(run: &Value) -> bool {
    run["pending"]["resume"] == true && run["pending"]["state"] == "executing"
}

/// The result a resumed call records, from the worker's answer (`Some`: the job's own
/// result) or its failure recorded on the pending call: "did not start" (no effect; the
/// repeat guard records nothing) or the restart's outcome-unknown result (recorded, so an
/// identical repeat is held).
pub fn settle<A: ActionCatalog>(run: &mut Value, answer: Option<Value>) -> Value {
    let pending = run["pending"].clone();
    let name = pending["name"].as_str().unwrap_or("");
    let call_id = pending["call_id"].as_str().unwrap_or("");
    let retry = A::retry(name);
    match answer {
        Some(value) => {
            let recorded = Some(&value);
            tools::retry_guard::record(run, name, &pending["arguments"], call_id, recorded, &retry);
            value
        }
        None if tools::failure::refused_before_dispatch(&pending["failure"]).is_some() => {
            json!({"status":"error","error_kind":"not_started","no_effect":true,
                "output":"The tool did not start: the app restarted before the tool worker began it. No effect occurred; you can try again."})
        }
        None => {
            tools::retry_guard::record(run, name, &pending["arguments"], call_id, None, &retry);
            super::batch::cut_off_result(run, &retry)
        }
    }
}

impl<
        S: ScopedStorage
            + ModelRecords
            + ToolJournal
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
            + SkillSources<S>
            + PromptSlots<S>
            + MainGuidance<S>
            + ModelDiagnostics<S>
            + InstallationAccess<S>
            + ContextDiagnostics<S>
            + ProviderUsage
            + StartupPolicy<S>
            + FollowupQueue<S>
            + super::native::NativeDispatch<S, C, B, H::Binding>,
    > Runtime<S, C, B, A, H, M, X>
{
    /// Settles the [`marked`] call of run `id`: asks the worker for the job's outcome without
    /// holding the loop gate (a running job is waited for, like the call itself), then
    /// records it under the gate if the run still waits on that call. A restart during the
    /// wait keeps the mark for the next start; a stop keeps the call for the stopped run.
    pub(super) async fn resume_cut_off(
        app: &Self,
        run: Value,
        id: &str,
        generation: &str,
        cancel: &CancellationToken,
    ) -> Result<ControlFlow<()>> {
        let pending = run["pending"].clone();
        let name = pending["name"].as_str().unwrap_or("").to_owned();
        let session = run["session_id"].as_str().unwrap_or("").to_owned();
        let job = pending["job_id"].as_str().unwrap_or("").to_owned();
        // As for a dispatch: the loop's stop and the run's own cancel both end the wait.
        let call_cancel = app.stop.child_token();
        let answer = tools::outcome::capture(tools::transport::resume_job(
            &name,
            &session,
            &app.tool_socket,
            &job,
            call_cancel.clone(),
        ));
        tokio::pin!(answer);
        let answer = loop {
            tokio::select! {
                answer = &mut answer => break answer,
                () = cancel.cancelled(), if !call_cancel.is_cancelled() => call_cancel.cancel(),
            }
        };
        let _guard = app.handles.gate.lock_step().await;
        let mut run = app.run(id).await?;
        if run["generation"] != generation || run["pending"]["id"] != pending["id"] || !marked(&run)
        {
            return Ok(ControlFlow::Break(()));
        }
        let answer = answer.and_then(|outcome| {
            tools::outcome::stage(&mut run, &outcome.metadata)?;
            Ok(outcome.content)
        });
        if let Err(error) = &answer {
            tools::failure::record(&mut run, error, None);
            if Self::preserve_restart_interruption(app, &mut run).await? {
                return Ok(ControlFlow::Break(()));
            }
        }
        if status(&run) != "running" {
            // Stopped while waiting: keep the call for the stopped run, as a dispatch does.
            let public = app.store.records().present_run(&run);
            app.store
                .save_run_observed(&mut run, "run_status", &public)
                .await?;
            return Ok(ControlFlow::Break(()));
        }
        let answer = answer.ok();
        if let Some(value) = answer
            .as_ref()
            .filter(|_| matches!(name.as_str(), "file_edit" | "file_write"))
        {
            let (args, pending_id) = (
                pending["arguments"].clone(),
                pending["id"].as_str().unwrap_or(""),
            );
            super::recovery::note_queued_edit(&mut run, &name, &args, pending_id, value);
        }
        let result = settle::<A>(&mut run, answer);
        Self::append_tool(&mut run, &result)?;
        app.store
            .save_run_observed(
                &mut run,
                "tool_result",
                &json!({"run_id":id,"name":name,"result":result}),
            )
            .await?;
        Ok(ControlFlow::Continue(()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tools::failure::{Code, Delivery, Failure, Stage};

    #[derive(Clone, Debug, PartialEq, Eq)]
    struct Catalog;
    impl ActionCatalog for Catalog {
        type Protection = String;
        fn supported(name: &str) -> bool {
            name == "commit_and_push"
        }
        fn default_protection(_: &str) -> Option<String> {
            None
        }
        fn is_read(name: &str) -> bool {
            name == "terminal_wait"
        }
    }

    const JOB: &str = "00000000-0000-4000-8000-0000000000b0";

    fn cut_off(name: &str) -> Value {
        json!({"pending":{"id":"p","call_id":"c","name":name,"state":"executing",
            "arguments":{"path":"a.txt","content":"x"},"job_id":JOB},
            "restart_interruption":{"kind":"runtime_restart","recorded_at":1}})
    }

    fn guard_state(run: &Value) -> Value {
        let key = tools::retry_guard::key("file_write", &json!({"path":"a.txt","content":"x"}));
        run["retry_guard"]["actions"][key]["state"].clone()
    }

    #[test]
    fn only_a_single_cut_off_worker_write_with_a_saved_job_is_marked() {
        let mut run = cut_off("file_write");
        assert!(mark::<Catalog>(&mut run));
        assert!(marked(&run));
        // A read (run again instead), an action-ledger tool, a tool that is not one worker
        // call, a call without a saved job id, and a call not executing keep today's path.
        let mut others = vec![
            cut_off("terminal_wait"),
            cut_off("commit_and_push"),
            cut_off("browser_click"),
            cut_off("file_write"),
            cut_off("file_write"),
        ];
        others[3]["pending"]["job_id"] = Value::Null;
        others[4]["pending"]["state"] = json!("requested");
        for mut run in others {
            assert!(!mark::<Catalog>(&mut run), "{run}");
            assert!(!marked(&run));
        }
    }

    #[test]
    fn a_resumed_call_records_its_own_result_never_starts_again_or_stays_unknown() {
        // The job finished (or ran to the end while the loop restarted): its real result.
        let mut run = cut_off("file_write");
        let done = json!({"status":"success","output":"written"});
        assert_eq!(settle::<Catalog>(&mut run, Some(done.clone())), done);
        assert_eq!(guard_state(&run), "completed");
        // The worker never started it: no effect, nothing held.
        let mut run = cut_off("file_write");
        let failure = Failure {
            retried: true,
            ..Failure::new(Stage::Acknowledge, Code::NotAcknowledged, Delivery::NotSent)
        };
        run["pending"]["failure"] = json!(failure);
        let result = settle::<Catalog>(&mut run, None);
        assert_eq!(result["error_kind"], "not_started");
        assert_eq!(result["no_effect"], true);
        assert!(guard_state(&run).is_null());
        // Unknown to the worker: today's restart result, and an identical repeat is held.
        let mut run = cut_off("file_write");
        let failure = Failure::new(
            Stage::ResponseRead,
            Code::DisconnectedResponse,
            Delivery::PossiblySent,
        );
        run["pending"]["failure"] = json!(failure);
        let result = settle::<Catalog>(&mut run, None);
        assert_eq!(result["error_kind"], "outcome_unknown", "{result}");
        assert!(result["output"]
            .as_str()
            .is_some_and(|text| text.contains("a planned app restart")));
        assert_eq!(guard_state(&run), "uncertain");
        assert!(matches!(
            tools::retry_guard::admit(
                &mut run,
                "file_write",
                &json!({"path":"a.txt","content":"x"}),
                "c2",
                &Catalog::retry("file_write"),
                None
            ),
            tools::retry_guard::Admission::Approve | tools::retry_guard::Admission::Held(_)
        ));
    }
}
