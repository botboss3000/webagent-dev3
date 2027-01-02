//! Engine-owned retry/backup/recovery state using the validated Models failover contract.
use crate::runtime::{config, ports::*, Runtime};
use crate::{context_accounting, context_assembly, now, provider};
use anyhow::{anyhow, Result};
use serde_json::{json, Value};
use webagent_models::backup_policy::BackupPolicy;
use webagent_models::catalog_switch::{CatalogBlocked, CatalogReason, OWNER_TEXT, READER_TEXT};
use webagent_models::model_selection::{self, SelectionPlan};
/// The run fields holding `role`'s admission-pinned plan and its own backup cursor.
fn role_fields(role: model_selection::ModelRole) -> Result<(&'static str, &'static str)> {
    match role {
        model_selection::ModelRole::Compaction => {
            Ok(("compaction_selection_plan", "compaction_failover_state"))
        }
        model_selection::ModelRole::RunStatus => {
            Ok(("run_status_selection_plan", "run_status_failover_state"))
        }
        _ => Err(anyhow!("No pinned plan for the {} role", role.label())),
    }
}

/// A dispatch view of `run` on `role`'s pinned plan and cursor: Compaction's folds or
/// the Run status call. Failover on it never touches the chat's plan.
pub fn role_dispatch_run(run: &Value, role: model_selection::ModelRole) -> Result<Value> {
    let (plan_field, state_field) = role_fields(role)?;
    let plan: model_selection::SelectionPlan = serde_json::from_value(run[plan_field].clone())
        .map_err(|_| match role {
            model_selection::ModelRole::Compaction => anyhow!(COMPACTION_REQUIRED),
            _ => anyhow!(
                "{} model required; appoint one on the agent's Model page before starting a new run",
                role.label()
            ),
        })?;
    if plan.role != role {
        return Err(anyhow!("Invalid {} role plan", role.label()));
    }
    let state: model_selection::FailoverState = serde_json::from_value(run[state_field].clone())?;
    let candidate = plan
        .candidates
        .get(state.candidate_index)
        .ok_or_else(|| anyhow!("{} candidates exhausted", role.label()))?;
    Ok(
        json!({"id":run["id"],"session_id":run["session_id"],"requester_user_id":run["requester_user_id"],"agent_id":run["agent_id"],"selection_plan":plan,"failover_state":state,
        "uncertain":run["uncertain"],"auto_resumes":run["auto_resumes"],"usage_resets":run["usage_resets"],"retry_rows":run["retry_rows"],
        "limit_waits":run["limit_waits"],"designer_hidden":run["designer_hidden"],"outside":run["outside"],
        "phase":run["phase"],"_activity_items":run["_activity_items"],"provider_selection":provider::ProviderSelection {
            provider:candidate.transport.provider_id(),model:candidate.upstream_model.clone()}.value()}),
    )
}

/// Seconds before each retry of a model call that was never sent because the app's own database
/// was busy. With the pool's own wait before each failure this outlasts a few busy minutes.
const DATABASE_WAITS: [u64; 3] = [5, 15, 45];

/// Take back the attempt counted for a model call that was never sent.
pub fn give_back_attempt(run: &mut Value) {
    run["attempt"] = json!(run["attempt"].as_u64().unwrap_or(0).saturating_sub(1));
}

/// Queue `run` again when the app's database was too busy to prepare its model call. Only for a
/// failure before the call was sent: nothing left the server and nothing changed, so repeating
/// it is safe. `counted` gives back the attempt the unsent call had already been charged. After
/// the last retry the run stops, ready to resume. False (the run is untouched) for any other
/// failure, or while an earlier tool call's outcome is uncertain.
pub fn retry_busy_database(run: &mut Value, error: &anyhow::Error, counted: bool) -> bool {
    if !webagent_storage::fault::busy(error) || run["uncertain"] == true {
        return false;
    }
    if counted {
        give_back_attempt(run);
    }
    let tries = run["database_retries"].as_u64().unwrap_or(0);
    let wait = usize::try_from(tries)
        .ok()
        .and_then(|tries| DATABASE_WAITS.get(tries));
    let Some(wait) = wait else {
        run["database_retries"] = json!(0);
        database_stop(run, error, "stopped");
        run["provider_recovery"] = json!({"version":1,"safe_to_resume":true});
        return true;
    };
    let text = format!("{DATABASE_RETRY}; retrying in {wait} s: {error}");
    retry_activity(
        run,
        json!({"type":"retry_scheduled","attempt":tries + 1,"of":DATABASE_WAITS.len(),
            "wait_seconds":wait,"error":text,"backup":false,"auto_resume":false,
            "offline":false,"reason":"database_busy"}),
    );
    run["database_retries"] = json!(tries + 1);
    run["provider_recovery"] = Value::Null;
    run["provider_retry_at"] = json!(now() + wait);
    run["status"] = json!("queued");
    run["error"] = json!(text);
    true
}

/// End `run` with `status` when `error` came from the app's own database, naming that instead of
/// the model; the full cause stays for operators. False (the run is untouched) otherwise.
pub fn database_stop(run: &mut Value, error: &anyhow::Error, status: &str) -> bool {
    if !webagent_storage::fault::database(error) {
        return false;
    }
    run["status"] = json!(status);
    run["error"] = json!(if webagent_storage::fault::busy(error) {
        DATABASE_BUSY
    } else {
        DATABASE_FAILED
    });
    run["provider_recovery"] = Value::Null;
    run["provider_retry_at"] = Value::Null;
    set_operator_detail(run, Some(format!("{error:#}")));
    true
}

/// A call the payer's catalog switch refused ([`CatalogBlocked`]). Nothing was sent and no
/// provider failed, so nothing is reported and no retry is used up: the run goes on with the
/// next model of its plan the switch allows and that has not failed in this run. With none it
/// ends by [`end_refused`]. False (the run is untouched) for any other error.
fn catalog_stop(run: &mut Value, error: &anyhow::Error) -> bool {
    let Some(blocked) = CatalogBlocked::in_error(error) else {
        return false;
    };
    give_back_attempt(run);
    run["provider_retry_at"] = Value::Null;
    run["provider_recovery"] = Value::Null;
    let plan = plan_of(run);
    let own = plan.as_ref().is_some_and(|plan| own_refused(run, plan));
    // No balance opens this one again.
    let closed = own || blocked.reason == CatalogReason::AdminsOnly;
    if let Some((plan, next)) = plan.and_then(|plan| {
        let next = next_allowed(run, &plan, blocked)?;
        Some((plan, next))
    }) {
        // Noted, or a refused model would hand the run back to it without end.
        let refused = current(run, &plan).map(|candidate| candidate.entry_id.clone());
        if let (Some(refused), Some(history)) = (
            refused.filter(|_| closed),
            run["failover_state"]["history"].as_array_mut(),
        ) {
            history.push(json!(model_selection::FailoverEvent {
                from_entry_id: refused,
                to_entry_id: plan.candidates[next].entry_id.clone(),
                reason: model_selection::FailureKind::ModelUnavailable,
            }));
        }
        move_to(run, &plan, next, "model_unavailable");
        run["provider_retry_at"] = json!(now());
        run["status"] = json!("queued");
        run["error"] = Value::Null;
        return true;
    }
    end_refused(run, blocked, own);
    true
}

/// End the step of a run the catalog switch leaves without a model. It waits (`paused`) until its
/// payer's catalog models may run again and then continues by itself (`balance_wait`), unless no
/// balance helps (a model for administrators only), a tool's effect is still uncertain, or it is
/// one tool call of an outside agent, which nobody can resume: those stop. A hidden Chat designer
/// run ends, since nobody can continue it and its page waits for an end. The run itself holds
/// only the neutral sentence; the reason is in its mark. `own` says that the refused model was
/// connected by the agent's owner.
pub fn end_refused(run: &mut Value, blocked: &CatalogBlocked, own: bool) {
    let hidden = run["designer_hidden"] == true;
    // An uncertain tool effect is settled first, by its own rules.
    let settled = run["uncertain"] != true;
    let waits = settled
        && !hidden
        && blocked.reason != CatalogReason::AdminsOnly
        && !crate::runtime::outside::call(run);
    run["provider_retry_at"] = Value::Null;
    run["provider_recovery"] = if settled && !hidden {
        json!({"version":1,"safe_to_resume":true})
    } else {
        Value::Null
    };
    run["error"] = json!(READER_TEXT);
    if waits {
        run["status"] = json!("paused");
        crate::balance_wait::begin(run, blocked, now());
    } else {
        run["status"] = json!(if hidden { "failed" } else { "stopped" });
        crate::balance_wait::clear(run);
        run["catalog_refusal"] = json!({"reason":blocked.reason,"owner":blocked.owner});
    }
    let closed = blocked.reason == CatalogReason::AdminsOnly;
    let own = own || (closed && plan_of(run).is_some_and(|plan| own_refused(run, &plan)));
    let model = run["provider_selection"]["model"]
        .as_str()
        .unwrap_or("unknown");
    let detail = if closed && !own {
        format!(
            "{model} is for administrators only in the Model Catalog, so it was not asked, and the \
             run has no other model to use instead."
        )
    } else if own {
        format!(
            "{model} is connected by the agent's owner and would run at the owner's cost, so it \
             was not asked, and the run has no catalog model to use instead."
        )
    } else if run["agent_id"] == webagent_configuration::designer::AGENT {
        "The plan or balance of the person using this agent does not allow catalog models now. \
         They pay for its calls, not the agent's owner, so no model was asked."
            .to_owned()
    } else {
        "The agent owner's plan or balance does not allow catalog models now, and the agent has \
         no own model to use instead."
            .to_owned()
    };
    set_operator_detail(run, Some(detail));
}

/// The model of `plan` that `run` is on.
fn current<'a>(run: &Value, plan: &'a SelectionPlan) -> Option<&'a model_selection::Candidate> {
    let index = run["failover_state"]["candidate_index"].as_u64()?;
    plan.candidates.get(usize::try_from(index).ok()?)
}

/// Whether the refused model is one the agent's owner connected, which only the built-in
/// Designer refuses (`LiveAccess::own_models_closed`).
fn own_refused(run: &Value, plan: &SelectionPlan) -> bool {
    current(run, plan).is_some_and(|current| current.platform.is_none())
}

/// The candidate a run on a refused model moves to: the next one in the plan's order, else an
/// earlier one the run left without a failure (a chat kept on its backup). A catalog model
/// refused for the payer's balance gives way to one that is not in the catalog, one for
/// administrators only to any other, and a refused own model to a Model Catalog entry; the check
/// of the next one comes with its call.
fn next_allowed(run: &Value, plan: &SelectionPlan, blocked: &CatalogBlocked) -> Option<usize> {
    let state: model_selection::FailoverState =
        serde_json::from_value(run["failover_state"].clone()).unwrap_or_default();
    let own_refused = own_refused(run, plan);
    let count = plan.candidates.len();
    let after = state.candidate_index.saturating_add(1).min(count)..count;
    after
        .chain(0..state.candidate_index.min(count))
        .find(|index| {
            let candidate = &plan.candidates[*index];
            let other_kind = if own_refused {
                candidate.platform.is_some()
            } else if blocked.reason == CatalogReason::AdminsOnly {
                true
            } else {
                !candidate.catalog_model()
            };
            other_kind
                && !state
                    .history
                    .iter()
                    .any(|event| event.from_entry_id == candidate.entry_id)
        })
}

/// Why a model counted as unavailable, for the filed issue: one fixed phrase per cause, never the
/// failure's own text, so different causes get separate entries (#498).
fn unavailable_reason(failure: Option<&provider::ProviderFailure>) -> &'static str {
    let Some(failure) = failure else {
        return "";
    };
    let text = failure.to_string();
    for (start, reason) in [
        (
            "No bridge client for this model can fork",
            "no bridge client can fork",
        ),
        ("No sandboxed bridge client", "no sandboxed bridge client"),
        ("Bridge is unavailable here", "no bridge in this process"),
        (
            "Selected model is unavailable",
            "model refused for this account",
        ),
    ] {
        if text.starts_with(start) {
            return reason;
        }
    }
    match failure.http_status {
        Some(404) => "model not found",
        _ => "another reason",
    }
}

/// The health target and reason of a failed model call, or `None` when the failure must not
/// mark the model: a billing or catalog refusal, a database error, a malformed request or
/// policy refusal, a cancelled call, or a reply that already started. A temporary error marks
/// only after its same-model retries are used up.
pub fn model_health_failure(
    run: &Value,
    error: &anyhow::Error,
    role: Option<model_selection::ModelRole>,
) -> Option<(String, webagent_models::health::HealthReason)> {
    use webagent_models::health::{candidate_target, failure_health_reason};
    if CatalogBlocked::in_error(error).is_some() {
        return None;
    }
    let failure = error.downcast_ref::<provider::ProviderFailure>()?;
    let (plan_value, state_value) = match role {
        Some(role) => {
            let (plan_field, state_field) = role_fields(role).ok()?;
            (
                run.get(plan_field).filter(|v| !v.is_null())?.clone(),
                run.get(state_field).cloned().unwrap_or(Value::Null),
            )
        }
        None => (
            run.get("selection_plan").filter(|v| !v.is_null())?.clone(),
            run.get("failover_state").cloned().unwrap_or(Value::Null),
        ),
    };
    let plan: SelectionPlan = serde_json::from_value(plan_value).ok()?;
    let state: model_selection::FailoverState =
        serde_json::from_value(state_value).unwrap_or_default();
    if failure.response_started || state.response_started || run["uncertain"] == true {
        return None;
    }
    let policy = plan.policy();
    let reason = failure_health_reason(failure.kind, state.retries >= policy.same_model_retries)?;
    let candidate = plan.candidates.get(state.candidate_index)?;
    Some((candidate_target(candidate), reason))
}

pub fn model_failure(run: &mut Value, error: &anyhow::Error) -> Result<()> {
    use model_selection::{FailoverState, FailureKind, NextAction};
    // Not the model's failure. Whether the call had been sent is unknown here, so no retry.
    if database_stop(run, error, "failed") || catalog_stop(run, error) {
        return Ok(());
    }
    let failure = error.downcast_ref::<provider::ProviderFailure>();
    let kind = failure.map(|e| e.kind).unwrap_or(FailureKind::Protocol);
    let plan: Option<SelectionPlan> = run
        .get("selection_plan")
        .filter(|v| !v.is_null())
        .map(|v| serde_json::from_value(v.clone()))
        .transpose()?;
    // The agent's policy pinned at admission; runs without a plan follow the live app policy.
    let policy = plan
        .as_ref()
        .map_or_else(BackupPolicy::live, SelectionPlan::policy);
    let mut state: FailoverState = run
        .get("failover_state")
        .filter(|v| !v.is_null())
        .map(|v| serde_json::from_value(v.clone()))
        .transpose()?
        .unwrap_or_default();
    state.response_started |= failure.is_some_and(|e| e.response_started);
    state.uncertain_tool_effect |= run["uncertain"] == true;
    // What the failed attempt was and how long it ran, for the chat's retry row. Captured before
    // a backup switch replaces the provider selection.
    let failed_model = run["provider_selection"]["model"]
        .as_str()
        .unwrap_or("")
        .to_owned();
    let failed_provider = run["provider_selection"]["provider"]
        .as_str()
        .unwrap_or("")
        .to_owned();
    // One person's own provider says nothing administrators could repair.
    let own_provider = failure.is_some()
        && failed_provider == webagent_models::provider::ProviderId::CUSTOM.as_str();
    // Provider failures become detected issues for the run's owner, counted when it is an
    // administrator or has Issue Reporting on (docs/issue-reporting.md, "System failures"):
    // model unavailable and real protocol errors at once, temporary errors past their hourly
    // limit; quota and the rest are not filed. Nor is a bridge whose own program is not running:
    // that is a computer switched off, which nobody could repair here (#670).
    if let Some(owner) = webagent_issue_reporting::system::run_owner(run) {
        let filed = match kind {
            FailureKind::ModelUnavailable if failure.is_some_and(|f| f.offline) => None,
            FailureKind::ModelUnavailable => Some("model_unavailable"),
            FailureKind::Protocol if failure.is_some() => Some("protocol"),
            FailureKind::Transient => Some("temporary"),
            _ => None,
        };
        if let Some(filed) = filed.filter(|_| !own_provider) {
            webagent_issue_reporting::system::report_provider(
                &failed_provider,
                filed,
                match kind {
                    FailureKind::ModelUnavailable => unavailable_reason(failure),
                    _ => "",
                },
                run["id"].as_str().unwrap_or(""),
                crate::now(),
                owner,
            );
        }
    }
    let failed_route = plan
        .as_ref()
        .and_then(|plan| plan.candidates.get(state.candidate_index))
        .and_then(|candidate| candidate.bridge_route.clone());
    // The failing model's own usage-limit auto-resume choice.
    let model_resumes = plan
        .as_ref()
        .and_then(|plan| plan.candidates.get(state.candidate_index))
        .is_some_and(|candidate| candidate.auto_resume_on_usage_reset);
    let elapsed = run
        .get("attempt_started_at")
        .and_then(Value::as_u64)
        .map_or(0, |started| crate::now().saturating_sub(started));
    let call = run["attempt"].as_u64().unwrap_or(0);
    let mut switched = None;
    let mut action = if let Some(plan) = &plan {
        let from = plan
            .candidates
            .get(state.candidate_index)
            .map(|c| c.upstream_model.clone());
        let action = state.failed(plan, kind, &policy);
        if action == NextAction::Backup {
            switched = Some(json!({"from_model":from,
                "to_model":plan.candidates[state.candidate_index].upstream_model,"reason":kind}));
            run["provider_selection"] = provider::ProviderSelection {
                provider: plan.candidates[state.candidate_index]
                    .transport
                    .provider_id(),
                model: plan.candidates[state.candidate_index]
                    .upstream_model
                    .clone(),
            }
            .value();
            run["attempt"] = json!(0);
        }
        action
    } else if kind == FailureKind::Transient
        && !state.response_started
        && !state.uncertain_tool_effect
        && state.retries < policy.same_model_retries
    {
        state.retries += 1;
        NextAction::Retry
    } else {
        NextAction::Terminal
    };
    // A provider whose own client is offline (a bridge) took nothing, so it resumes like a
    // temporary error once no alias is left.
    // A hidden Chat designer chat does not wait for a bridge client to come back or for a usage
    // limit to reset: the person is looking at a locked element, so the run ends at once and they
    // ask again (docs/designer-agent.md). A short provider failure still retries and resumes.
    let hidden_designer = run["designer_hidden"] == true;
    let resumable = (kind == FailureKind::Transient
        || failure.is_some_and(|e| e.offline) && !hidden_designer)
        && !state.response_started
        && !state.uncertain_tool_effect;
    // An offline bridge client gets its own short resume schedule (30 s, 2 min, 5 min by
    // default) before the generic auto-resume below: a client that comes back should give the
    // run back quickly, and the chat counts down to the next attempt instead of only saying
    // the run waits. Offline failures never spent same-model retries, so this budget is
    // counted separately, per run, in `offline_resumes`.
    let offline = failure.is_some_and(|e| e.offline);
    let offline_tries = run["offline_resumes"].as_u64().unwrap_or(0);
    let offline_resume = offline
        && resumable
        && action == NextAction::Terminal
        && offline_tries < u64::from(policy.offline_resume_attempts);
    if offline_resume {
        run["attempt"] = json!(0);
        run["offline_resumes"] = json!(offline_tries + 1);
        action = NextAction::Retry;
    }
    // Once the retries and aliases run out on a run that is safe to resume, resume it
    // automatically after `auto_resume_after_seconds`, at most `auto_resume_attempts` times per
    // run, with a fresh retry budget. It stays queued, so Stop cancels it like any queued retry.
    let resumes = run["auto_resumes"].as_u64().unwrap_or(0);
    let auto_resume = resumable
        && action == NextAction::Terminal
        && resumes < u64::from(policy.auto_resume_attempts);
    if auto_resume {
        state.retries = 0;
        // A fresh budget includes the per-call attempt limit (the capability level's runtime attempts), as for a
        // backup switch; otherwise the resumed dispatch pauses at once at the attempt limit.
        run["attempt"] = json!(0);
        run["auto_resumes"] = json!(resumes + 1);
        action = NextAction::Retry;
    }
    // A bridge usage limit with no backup left waits for the limit to reset when the failing
    // model allows it (its `auto_resume_on_usage_reset`), then resumes after the reported reset
    // plus a margin that doubles on each wait, or on a fallback schedule when no reset time is
    // known, at most eight times per run (a limit can outlive its reset by minutes). Nothing was
    // sent, so the resumed call is the same turn, never a new user message.
    let usage_resets = run["usage_resets"].as_u64().unwrap_or(0);
    let usage_wait = match failure.and_then(|e| e.resets_at) {
        Some(at) => usage_reset_wait(at, now(), usage_resets),
        None => Some(usage_fallback_wait(usage_resets)),
    };
    let usage_reset = kind == FailureKind::QuotaExhausted
        && !hidden_designer
        && model_resumes
        && !state.response_started
        && !state.uncertain_tool_effect
        && action == NextAction::Terminal
        && usage_resets < USAGE_RESET_ATTEMPTS
        && usage_wait.is_some();
    // Allowed but not possible: say why the run stops instead of waiting for the reset.
    if kind == FailureKind::QuotaExhausted
        && model_resumes
        && action == NextAction::Terminal
        && !usage_reset
    {
        let reason = usage_reset_refusal(
            state.response_started,
            state.uncertain_tool_effect,
            usage_resets,
        );
        retry_activity(
            run,
            json!({"type":"usage_reset_unscheduled","reason":reason}),
        );
    }
    if usage_reset {
        state.retries = 0;
        run["attempt"] = json!(0);
        run["usage_resets"] = json!(usage_resets + 1);
        begin_limit_wait(run);
        // The resumed call compacts first when over the trigger (run.rs), so the fresh
        // bridge session starts from the folded context.
        run["usage_resume"] = json!(true);
        action = NextAction::Retry;
    }
    let wait = if let (true, Some(wait)) = (usage_reset, usage_wait) {
        wait
    } else if offline_resume {
        offline_wait(&policy, offline_tries + 1)
    } else if auto_resume {
        policy.auto_resume_after_seconds
    } else {
        retry_delay(&policy, &state, failure.and_then(|f| f.retry_after))
    };
    let detail: String = error.to_string().chars().take(300).collect();
    // Kept for the operator's "model unreachable" row if a later limit stops this call.
    run["last_model_error"] = json!(detail);
    if action != NextAction::Terminal {
        let mut item = json!({"type":"retry_scheduled",
            "attempt":if offline_resume { offline_tries + 1 } else { u64::from(state.retries) },
            "of":if offline_resume { u64::from(policy.offline_resume_attempts) }
                else { u64::from(policy.same_model_retries) },
            "wait_seconds":wait,"error":detail,
            "backup":action == NextAction::Backup && !offline_resume,
            "auto_resume":auto_resume || offline_resume || usage_reset,"offline":offline_resume,
            "usage_reset":usage_reset,
            "elapsed_seconds":elapsed,"model":failed_model,"provider":failed_provider,
            "route":failed_route,"reason":kind,"call":call});
        if let Some(switch) = switched.as_ref().and_then(Value::as_object) {
            item.as_object_mut().unwrap().extend(switch.clone());
        }
        retry_activity(run, item);
    }
    // This encrypted marker permits an explicit new retry budget, never an
    // automatic reset. Partial responses and uncertain effects cannot set it.
    run["provider_recovery"] = if resumable && action == NextAction::Terminal {
        json!({"version":1,"safe_to_resume":true})
    } else {
        Value::Null
    };
    run["provider_retry_at"] = if action != NextAction::Terminal {
        json!(now() + wait)
    } else {
        Value::Null
    };
    run["failover_state"] = serde_json::to_value(state)?;
    run["status"] = json!(match action {
        NextAction::Retry | NextAction::Backup => "queued",
        NextAction::Terminal if resumable => "stopped",
        NextAction::Terminal => "failed",
    });
    // Nor is a computer that is switched off a fault of the app (#670).
    if (own_provider || offline) && run["status"] == "failed" {
        // As if already filed, so saving the run files nothing (`failure_to_file`).
        run["failure_filed"] = json!(true);
    }
    // A switch to the next alias is silent: the activity group's retry row records it.
    run["error"] = match action {
        NextAction::Retry if offline_resume => json!(format!(
            "{OFFLINE_RESUME}; waiting for a paired client to return; retrying in {wait} s: {error}"
        )),
        NextAction::Retry if auto_resume => json!(format!(
            "{AUTO_RESUME}; resuming automatically in {wait} s: {error}"
        )),
        NextAction::Retry if usage_reset => json!(format!(
            "{USAGE_RESET}; resuming automatically after it resets, in {wait} s: {error}"
        )),
        NextAction::Retry => json!(format!("{BOUNDED_RETRY}; bounded retry: {error}")),
        NextAction::Backup | NextAction::Terminal => Value::Null,
    };
    if action == NextAction::Terminal {
        model_unreachable(
            run,
            if resumable {
                "retries, backup models and automatic resumes used up"
            } else {
                "no safe retry or eligible backup model remains"
            },
            kind,
        );
    }
    Ok(())
}

/// Start of the error a run carries while a same-model retry of its model call is queued.
const BOUNDED_RETRY: &str = "Transient provider failure";
/// Start of the error a run carries while a call the busy app database held up is queued again.
const DATABASE_RETRY: &str = "App database busy";
/// Start of the error a run carries while an automatic resume of its model call is queued.
const AUTO_RESUME: &str = "Provider still failing";
/// Start of the error a run carries while an offline-client resume of its model call is queued.
const OFFLINE_RESUME: &str = "Bridge client offline";
/// Start of the error a run carries while it waits for a bridge usage limit to reset.
const USAGE_RESET: &str = "Usage limit reached";
/// How many usage-limit waits one run gets: the first, and more while the limit outlives it.
const USAGE_RESET_ATTEMPTS: u64 = 8;
/// The longest usage-limit wait (a weekly window plus a day); a later reset is not waited for.
const USAGE_RESET_MAX_WAIT: u64 = 8 * 24 * 3600;

/// Seconds until a usage limit's reset at `resets_at` plus a margin of 2 min that doubles on
/// each earlier wait (at most 30 min), or None past the longest wait.
fn usage_reset_wait(resets_at: u64, now: u64, waits: u64) -> Option<u64> {
    let margin = (120u64 << waits.min(8)).min(1800);
    let wait = resets_at.saturating_sub(now) + margin;
    (wait <= USAGE_RESET_MAX_WAIT).then_some(wait)
}

/// Seconds to wait on a usage limit with no readable reset time: 15 min, 30 min, then hourly.
fn usage_fallback_wait(waits: u64) -> u64 {
    (900u64 << waits.min(8)).min(3600)
}

/// A usage-limit wait begins (a provider limit's scheduled resume, or the daily limit's
/// pause): `limit_waits` counts them and `limit_wait` names the open one, so its push
/// notification is sent once (`docs/push-notifications.md`, "Continued by itself"). Not the
/// error text or `usage_resume`, which other steps clear or reuse.
pub fn begin_limit_wait(run: &mut Value) {
    crate::balance_wait::clear(run);
    let waits = run["limit_waits"].as_u64().unwrap_or(0) + 1;
    run["limit_waits"] = json!(waits);
    run["limit_wait"] = json!(waits);
}

/// Clear a queued retry's error once the retried model call answers, so a run that goes on
/// to complete does not still say it is retrying; the activity's retry row keeps the record.
/// An open wait, for a usage limit or for the payer's balance, ends here, whatever the error text
/// says: it becomes
/// `push_resumed` (one "continued by itself" notification); otherwise that marker goes.
pub fn retry_answered(run: &mut Value) {
    if let Some(fields) = run.as_object_mut() {
        fields.remove("database_retries");
        fields.remove("catalog_refusal");
        let limit = fields.remove("limit_wait");
        let mark = fields.remove("balance_wait").unwrap_or_default();
        fields.remove("push_resumed_payer");
        // Its notification takes the place of the one that said it waits, which differs for the
        // person who pays.
        let wait = if mark["wait"].is_u64() {
            fields.insert("push_resumed_payer".into(), json!(mark["owner"] == true));
            Some(mark["wait"].clone())
        } else {
            limit
        };
        match wait {
            Some(wait) if wait.is_u64() => {
                fields.insert("push_resumed".into(), wait);
            }
            _ => {
                fields.remove("push_resumed");
            }
        }
    }
    if run["error"].as_str().is_some_and(|error| {
        error.starts_with(BOUNDED_RETRY)
            || error.starts_with(AUTO_RESUME)
            || error.starts_with(OFFLINE_RESUME)
            || error.starts_with(USAGE_RESET)
            || error.starts_with(DATABASE_RETRY)
    }) {
        run["error"] = Value::Null;
    }
}

/// The chat notice for a model that cannot be reached. It names no model, provider or
/// recovery detail; those go to the operator row below.
pub const MODEL_UNREACHABLE: &str = "The model is unreachable";

/// The app's own database had no free connection, or stayed locked, for too long.
pub const DATABASE_BUSY: &str = "The app's own database was too busy to finish this step; \
     the model is not the problem. Wait a minute, then try again";
/// The app's own database failed in a way waiting does not fix.
pub const DATABASE_FAILED: &str = "The app's own database failed on this step; the model is \
     not the problem";

/// The provider rejected the request because it no longer fits the model's context window.
pub const CONTEXT_LIMIT: &str = "The conversation no longer fits the model's context window";
/// A context summary outgrew the summarizer's window before it could run.
pub const SUMMARY_CONTEXT_LIMIT: &str = "The context summary exceeded the model's context \
     window; lower the summary input limit or choose a larger Compaction model";
/// A fold needs the Compaction model and the agent has no usable one.
pub const COMPACTION_REQUIRED: &str = "Compaction model required: this chat's history must be \
     summarized and the agent has no usable Compaction model. An agent manager can appoint one \
     on the agent's Model page; then resume";
/// Start of the error a run pauses with when the Compaction model and its backups all failed.
pub const COMPACTION_FAILED: &str = "Compaction failed";
/// The provider's usage limit for this account was reached.
pub const PROVIDER_QUOTA: &str =
    "The provider's usage limit for this account was reached; try again after it resets";
/// The provider rejected the stored credentials.
pub const PROVIDER_CREDENTIALS: &str = "The provider rejected the stored credentials";
/// The model is not available from its provider.
pub const MODEL_UNAVAILABLE: &str = "The model is not available from its provider";

/// The model answered and declined: its provider ended the answer as a refusal.
pub const MODEL_REFUSED: &str =
    "The model declined to answer. Rephrase the request, or use another model";

/// The notice's next step, naming the agent administrator's contact email when one is set.
pub fn model_unreachable_guidance(contact: Option<&str>) -> String {
    match contact {
        Some(email) => {
            format!("Use a different session to resume, or contact the administrator at {email}.")
        }
        None => "Use a different session to resume, or contact the administrator.".into(),
    }
}

/// Chat text for a run stopped on a setup or internal error only an administrator can fix.
pub const NEEDS_ADMIN: &str = "This agent needs its administrator's attention";

/// What a person sees when the agent they use is refused to everyone but its owner (#432: the
/// owner account is restricted); it never says why.
pub const AGENT_UNAVAILABLE: &str = "This agent is not available right now";

/// A queued run ended because its person lost access for good (#440); it never says why.
pub const ACCESS_LOST: &str = "You no longer have access to this agent, so this run was stopped.";
/// A queued run ended because its agent is archived (#440).
pub const AGENT_GONE: &str = "This agent is no longer available, so this run was stopped.";

/// What a refused queued run does next (#440): stop with a text, or wait and keep (or start)
/// counting from `since`, the time of its first refusal without a break.
#[derive(Debug, PartialEq, Eq)]
pub enum RefusedRun {
    Stop(&'static str),
    Wait { since: u64 },
}

/// The decision for a queued run refused with `refusal` at `now`, refused since
/// `refused_since`; a passing refusal ends it after `expiry` seconds without a break.
pub fn refused_run(
    refusal: webagent_access::authority::Refusal,
    refused_since: Option<u64>,
    now: u64,
    expiry: u64,
) -> RefusedRun {
    use webagent_access::authority::Refusal;
    match refusal {
        Refusal::AccessLost => RefusedRun::Stop(ACCESS_LOST),
        Refusal::AgentGone => RefusedRun::Stop(AGENT_GONE),
        Refusal::Passing => {
            let since = refused_since.unwrap_or(now);
            if now.saturating_sub(since) >= expiry {
                RefusedRun::Stop(ACCESS_LOST)
            } else {
                RefusedRun::Wait { since }
            }
        }
    }
}

/// Run errors a chat user can act on, or that name nothing internal, shown as written.
const USER_ERRORS: [&str; 33] = [
    MODEL_UNREACHABLE,
    DATABASE_BUSY,
    DATABASE_FAILED,
    CONTEXT_LIMIT,
    SUMMARY_CONTEXT_LIMIT,
    COMPACTION_REQUIRED,
    COMPACTION_FAILED,
    PROVIDER_QUOTA,
    PROVIDER_CREDENTIALS,
    MODEL_UNAVAILABLE,
    MODEL_REFUSED,
    "Cancelled by user",
    "Stopped by global shutoff",
    "Approval withdrawn",
    "Parallel write outcome",
    "Background summary interrupted",
    "This run reached its limit",
    "The model used all",
    "Access changed",
    ACCESS_LOST,
    AGENT_GONE,
    AGENT_UNAVAILABLE,
    "Paused for app update",
    "Recovered after interruption",
    "Storage is full",
    "Tool outcome",
    "Build result awaits",
    "Read tool interrupted",
    "Provider request interrupted",
    "Context summary interrupted",
    "Daily usage limit reached",
    "This run reached its time limit",
    READER_TEXT,
];

const RETRY_SCHEDULED: &str = "The model did not answer; a retry is scheduled";
const RESUME_SCHEDULED: &str = "The model did not answer; an automatic resume is scheduled";
const NO_CLIENT: &str = "No client for this model is connected; the run retries automatically";
const USAGE_RESUMES: &str =
    "The model's usage limit is reached; the run resumes automatically after it resets";
/// The texts [`public_error`] puts in place of a cause.
const REPLACEMENT_TEXTS: [&str; 5] = [
    NEEDS_ADMIN,
    RETRY_SCHEDULED,
    RESUME_SCHEDULED,
    NO_CLIENT,
    USAGE_RESUMES,
];

/// What a reader sees of a stored run-error note that may predate public notes: a text
/// [`public_error`] already produced stays, anything else goes through it. So a note saved
/// from a raw error before notes were made public shows the public text, and a public one is
/// never replaced.
pub fn public_note(note: &str) -> &str {
    if REPLACEMENT_TEXTS.contains(&note) {
        note
    } else {
        public_error(note)
    }
}

/// What every chat reader sees of a run error. Setup, policy and internal errors become
/// `NEEDS_ADMIN`; agent operators read the full text in the notice's `detail`. A retry keeps
/// its count and drops the cause.
pub fn public_error(error: &str) -> &str {
    if error.starts_with("Retrying (") {
        return error.find("): ").map_or(error, |end| &error[..=end]);
    }
    // A model retry error stays only while the retry is still to come ([`retry_answered`]).
    if error.starts_with(BOUNDED_RETRY) {
        return RETRY_SCHEDULED;
    }
    if error.starts_with(AUTO_RESUME) {
        return RESUME_SCHEDULED;
    }
    if error.starts_with(OFFLINE_RESUME) {
        return NO_CLIENT;
    }
    if error.starts_with(DATABASE_RETRY) {
        return "The app's database is busy; a retry is scheduled";
    }
    if error.starts_with(USAGE_RESET) {
        return USAGE_RESUMES;
    }
    // Everyone in the chat reads this. The chat puts the owner's text back for the owner alone.
    if error == OWNER_TEXT {
        return READER_TEXT;
    }
    if USER_ERRORS.iter().any(|known| error.starts_with(known)) {
        error
    } else {
        NEEDS_ADMIN
    }
}

/// Record (or clear) an operator-only detail for the error the run now carries. It is kept
/// beside that exact error text, so a later different error never shows a stale detail. Chat
/// readers never receive it: the run's `error` (and the session notification copied from it)
/// stay as they were.
pub fn set_operator_detail(run: &mut Value, detail: Option<String>) {
    match detail {
        Some(detail) => run["error_detail"] = json!({"error": run["error"], "detail": detail}),
        None => {
            if let Some(fields) = run.as_object_mut() {
                fields.remove("error_detail");
            }
        }
    }
}

/// The operator-only detail recorded for exactly `error`, if any ([`set_operator_detail`]).
pub fn operator_detail<'r>(run: &'r Value, error: &str) -> Option<&'r str> {
    let recorded = &run["error_detail"];
    (recorded["error"].as_str() == Some(error))
        .then(|| recorded["detail"].as_str())
        .flatten()
}

/// Whether a run error sends the chat user to the agent administrator.
pub fn needs_admin(error: &str) -> bool {
    matches!(
        error,
        MODEL_UNREACHABLE | PROVIDER_CREDENTIALS | DATABASE_FAILED
    ) || public_error(error) == NEEDS_ADMIN
}

/// Whether a stopped call carries the operator-only model/provider detail row.
pub fn unreachable_class(error: &str) -> bool {
    matches!(
        error,
        MODEL_UNREACHABLE
            | CONTEXT_LIMIT
            | SUMMARY_CONTEXT_LIMIT
            | PROVIDER_QUOTA
            | PROVIDER_CREDENTIALS
            | MODEL_UNAVAILABLE
            | MODEL_REFUSED
    )
}

/// The step that sends a chat user to the agent administrator, naming the contact email
/// (Identity → Profile) when one is set.
pub fn contact_administrator(contact: Option<&str>) -> String {
    match contact {
        Some(email) => format!("Contact the administrator at {email}."),
        None => "Contact the administrator.".into(),
    }
}

/// The agent administrator's contact email (Identity → Profile), if one is set.
pub async fn admin_contact(
    store: &impl crate::ports::AgentMetadata,
    agent: &str,
) -> Result<Option<String>> {
    use crate::ports::AgentMetadata;
    use webagent_access::storage::RecordCodec;
    let view = store.for_agent(agent).await?;
    let blob: Vec<u8> = sqlx::query_scalar("SELECT metadata FROM agents WHERE id=?")
        .bind(agent)
        .fetch_one(view.agent_pool())
        .await?;
    let metadata = view.unseal(&blob)?;
    Ok(metadata["admin_contact_email"]
        .as_str()
        .filter(|email| !email.is_empty())
        .map(str::to_owned))
}

/// Stop a call whose model could not be reached: the chat shows only `MODEL_UNREACHABLE`,
/// and an activity row (run logs, administrators only) records the model, provider, what
/// recovery was tried and the last error.
pub fn model_unreachable(run: &mut Value, stopped_by: &str, kind: model_selection::FailureKind) {
    let plan: Option<SelectionPlan> = serde_json::from_value(run["selection_plan"].clone()).ok();
    let policy = plan
        .as_ref()
        .map_or_else(BackupPolicy::live, SelectionPlan::policy);
    let backups = plan
        .as_ref()
        .map_or(0, |plan| plan.candidates.len().saturating_sub(1));
    let state = &run["failover_state"];
    let model = run["provider_selection"]["model"]
        .as_str()
        .unwrap_or("unknown");
    let provider = run["provider_selection"]["provider"]
        .as_str()
        .unwrap_or("unknown");
    let detail = format!(
        "Model {model} on provider {provider}. Recovery tried: {retries} of {retry_limit} \
         same-model retries, backup models {used} of {backups}, automatic resumes {resumes} of \
         {resume_limit}, offline client resumes {offline_tries} of {offline_limit}. \
         Stopped: {stopped_by}. Last error: {error}",
        retries = state["retries"].as_u64().unwrap_or(0),
        retry_limit = policy.same_model_retries,
        used = state["candidate_index"].as_u64().unwrap_or(0),
        resumes = run["auto_resumes"].as_u64().unwrap_or(0),
        resume_limit = policy.auto_resume_attempts,
        offline_tries = run["offline_resumes"].as_u64().unwrap_or(0),
        offline_limit = policy.offline_resume_attempts,
        error = run["last_model_error"].as_str().unwrap_or("none recorded"),
    );
    let item = json!({"type":"model_unreachable","model":model,"provider":provider,
        "detail":&detail});
    // Name the actual class of failure the chat user can act on; the operator row keeps the
    // model, provider and recovery detail below.
    run["error"] = json!(match kind {
        model_selection::FailureKind::ContextLimit
            if run["phase"].as_str() == Some("compacting") =>
        {
            SUMMARY_CONTEXT_LIMIT
        }
        model_selection::FailureKind::ContextLimit => CONTEXT_LIMIT,
        model_selection::FailureKind::QuotaExhausted => PROVIDER_QUOTA,
        model_selection::FailureKind::InvalidCredentials => PROVIDER_CREDENTIALS,
        model_selection::FailureKind::ModelUnavailable => MODEL_UNAVAILABLE,
        model_selection::FailureKind::PolicyRejected
            if run["last_model_error"] == webagent_models::transport::ANSWER_REFUSED =>
        {
            MODEL_REFUSED
        }
        _ => MODEL_UNREACHABLE,
    });
    // The chat notice shows this to agent operators only.
    run["unreachable_detail"] = json!(detail);
    retry_activity(run, item);
}
pub use webagent_models::backup_policy::response_start_seconds as response_start;

/// BACKUP STICK. A session stays on the alias that last answered for it, so that model's
/// provider cache keeps serving: `model_backup:{sid}` holds `{from, to}` (entry ids of the
/// plan's first model and that alias). The next major reorder, when no cache is left to lose,
/// tries the first model again.
pub fn stick_key(session: &str) -> String {
    format!("model_backup:{session}")
}

/// Start a run on the alias its session's stick names, when the stick fits the run's plan.
pub fn apply_stick(run: &mut Value, stick: &Value) -> bool {
    let Some(plan) = plan_of(run) else {
        return false;
    };
    let at = |entry: &Value| {
        plan.candidates
            .iter()
            .position(|c| entry.as_str() == Some(c.entry_id.as_str()))
    };
    match at(&stick["to"]) {
        Some(index)
            if index > 0
                && at(&stick["from"]) == Some(0)
                && run["failover_state"]["candidate_index"] == 0 =>
        {
            move_to(run, &plan, index, "backup_in_use");
            run["backup_stick"] = json!(index);
            true
        }
        _ => false,
    }
}

/// At a major reorder: move a run on an alias back to the plan's first model, once per run.
/// The caller clears the session's stick.
pub fn first_model_again(run: &mut Value) -> bool {
    let on_alias = run["failover_state"]["candidate_index"]
        .as_u64()
        .is_some_and(|index| index > 0);
    let Some(plan) = plan_of(run).filter(|_| on_alias && run["first_model_retried"] != true) else {
        return false;
    };
    move_to(run, &plan, 0, "first_model_again");
    run["first_model_retried"] = json!(true);
    run["backup_stick"] = Value::Null;
    true
}

/// After a reply: the stick to save when an alias answered and the session's stick is older.
pub fn stick_to_save(run: &mut Value) -> Option<Value> {
    let index = run["failover_state"]["candidate_index"]
        .as_u64()
        .filter(|index| *index > 0 && run["backup_stick"] != json!(index))?;
    let candidates = &run["selection_plan"]["candidates"];
    let stick =
        json!({"from":candidates[0]["entry_id"],"to":candidates[index as usize]["entry_id"]});
    run["backup_stick"] = json!(index);
    Some(stick)
}

fn plan_of(run: &Value) -> Option<SelectionPlan> {
    serde_json::from_value(run["selection_plan"].clone()).ok()
}

/// Point the run at candidate `index` with a fresh retry budget and an activity row.
fn move_to(run: &mut Value, plan: &SelectionPlan, index: usize, reason: &str) {
    let from = run["failover_state"]["candidate_index"]
        .as_u64()
        .and_then(|current| plan.candidates.get(current as usize))
        .map(|c| c.upstream_model.clone());
    let to = &plan.candidates[index];
    run["failover_state"]["candidate_index"] = json!(index);
    run["failover_state"]["retries"] = json!(0);
    run["provider_selection"] = provider::ProviderSelection {
        provider: to.transport.provider_id(),
        model: to.upstream_model.clone(),
    }
    .value();
    run["attempt"] = json!(0);
    retry_activity(
        run,
        json!({"type":"retry_scheduled","wait_seconds":0,"backup":true,"auto_resume":false,
            "from_model":from,"to_model":to.upstream_model,"reason":reason}),
    );
}
/// Why a usage-limit wait the app allows could not be scheduled, in the order the checks apply.
fn usage_reset_refusal(started: bool, uncertain: bool, waits: u64) -> &'static str {
    if started {
        "a reply had already started"
    } else if uncertain {
        "a tool's effect is uncertain"
    } else if waits >= USAGE_RESET_ATTEMPTS {
        "all eight waits are used up"
    } else {
        "the reset is more than 8 days away"
    }
}

/// Record that a run resumed after a usage-limit wait: the bridge history revision it sent,
/// the fold it started from and whether it waited for a summary first.
pub(crate) fn usage_resumed_activity(run: &mut Value, revision: u64, fold: Value, waited: bool) {
    retry_activity(
        run,
        json!({"type":"usage_resumed","revision":revision,"fold":fold,"waited_for_summary":waited}),
    );
}

/// Record an activity-only row for a scheduled retry; context assembly skips `retry:` steps.
fn retry_activity(run: &mut Value, item: Value) {
    let count = run["retry_rows"].as_u64().unwrap_or(0) + 1;
    run["retry_rows"] = json!(count);
    let entry = json!({"step":format!("retry:{count}"),"item":item});
    match run["_activity_items"].as_array_mut() {
        Some(items) => items.push(entry),
        None => run["_activity_items"] = json!([entry]),
    }
}

/// Seconds before the next attempt, from the run's backup policy. An alias starts after the
/// first delay.
pub(crate) fn retry_delay(
    policy: &BackupPolicy,
    state: &model_selection::FailoverState,
    retry_after: Option<u64>,
) -> u64 {
    let entropy = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| u64::from(d.subsec_nanos()))
        .unwrap_or(0);
    policy.delay(state.retries, retry_after, entropy)
}

/// Seconds before the next offline-client resume (1-based), from the policy's own short
/// offline schedule, with the same time-derived jitter as a same-model retry.
fn offline_wait(policy: &BackupPolicy, attempt: u64) -> u64 {
    let entropy = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| u64::from(d.subsec_nanos()))
        .unwrap_or(0);
    policy.offline_delay(u8::try_from(attempt).unwrap_or(u8::MAX), entropy)
}

/// How a fold goes on after its Compaction model failed for good (`run["compaction_takeover"]`).
/// In pieces on the same models first, then the chat's own model: the request was refused for its
/// size, or its answer was cut off or unusable.
pub const TAKEOVER_PIECES: &str = "pieces";
/// On the chat's own model at once: the Compaction model and its backups cannot be reached.
pub const TAKEOVER_RUNNING: &str = "running";

/// The takeover ([`TAKEOVER_PIECES`]) for a fold whose single call ended with `kind` and has no
/// same-model retry or backup left. `None` when nothing else may be asked: the call was cancelled
/// or refused by policy, or the chat's own model is one of those that failed.
fn compaction_takeover(run: &Value, kind: model_selection::FailureKind) -> Option<&'static str> {
    use model_selection::FailureKind;
    let chat = &run["selection_plan"]["candidates"];
    let index = run["failover_state"]["candidate_index"]
        .as_u64()
        .unwrap_or(0);
    let own = chat[usize::try_from(index).ok()?]["entry_id"].as_str()?;
    match kind {
        FailureKind::Cancelled | FailureKind::PolicyRejected => None,
        FailureKind::ContextLimit | FailureKind::Protocol | FailureKind::MalformedRequest => {
            Some(TAKEOVER_PIECES)
        }
        _ => {
            let failed = run["compaction_selection_plan"]["candidates"]
                .as_array()
                .is_some_and(|all| all.iter().any(|one| one["entry_id"] == own));
            (!failed).then_some(TAKEOVER_RUNNING)
        }
    }
}

/// Record a failed call on `role`'s own pinned plan and cursor; the chat's plan is untouched.
/// When a fold's Compaction model and every backup have failed, the run goes on at once with
/// [`compaction_takeover`] instead of waiting for them. With none it pauses with a message
/// naming Compaction, and its cursor starts again from the first model so resuming retries.
pub fn role_model_failure(
    run: &mut Value,
    role: model_selection::ModelRole,
    error: &anyhow::Error,
) -> Result<()> {
    let (_, state_field) = role_fields(role)?;
    // The role's models did nothing wrong: their cursor and retry budget stay as they are. A
    // failed summary pauses the run, as below.
    let ended = if role == model_selection::ModelRole::Compaction {
        "paused"
    } else {
        "failed"
    };
    if database_stop(run, error, ended) {
        return Ok(());
    }
    let mut dispatch = role_dispatch_run(run, role)?;
    let waits = |run: &Value| {
        ["auto_resumes", "offline_resumes", "usage_resets"]
            .map(|field| run[field].as_u64().unwrap_or(0))
    };
    let waited = waits(&dispatch);
    model_failure(&mut dispatch, error)?;
    // A wait for the same models counts as none left: another one can write the summary now.
    let none_left = dispatch["status"] != "queued" || waits(&dispatch) != waited;
    if role == model_selection::ModelRole::Compaction
        && none_left
        && CatalogBlocked::in_error(error).is_none()
    {
        let kind = error
            .downcast_ref::<provider::ProviderFailure>()
            // A summary the model declined may still work in smaller blocks or on another model.
            .filter(|failure| failure.to_string() != webagent_models::transport::ANSWER_REFUSED)
            .map_or(model_selection::FailureKind::Protocol, |failure| {
                failure.kind
            });
        if let Some(takeover) = compaction_takeover(run, kind) {
            let detail: String = error.to_string().chars().take(300).collect();
            let from = role_dispatch_run(run, role)?["provider_selection"]["model"].clone();
            run["compaction_takeover"] = json!(takeover);
            run[state_field] = json!(model_selection::FailoverState::default());
            run["failure_filed"] = dispatch["failure_filed"].clone();
            run["provider_recovery"] = Value::Null;
            run["provider_retry_at"] = json!(now());
            run["status"] = json!("queued");
            run["error"] = Value::Null;
            let to = if takeover == TAKEOVER_RUNNING {
                run["provider_selection"]["model"].clone()
            } else {
                // The chat's row reads "Switched from … to smaller requests".
                json!("smaller requests")
            };
            retry_activity(
                run,
                json!({"type":"retry_scheduled","wait_seconds":0,"backup":true,
                    "auto_resume":false,"from_model":from,"to_model":to,"model":from,
                    "error":detail,"reason":kind,"takeover":takeover}),
            );
            return Ok(());
        }
    }
    run[state_field] = dispatch["failover_state"].clone();
    for field in [
        "auto_resumes",
        "offline_resumes",
        "usage_resets",
        "usage_resume",
        "limit_waits",
        "limit_wait",
        "retry_rows",
        "_activity_items",
        "failure_filed",
    ] {
        run[field] = dispatch[field].clone();
    }
    run["provider_recovery"] = dispatch["provider_recovery"].clone();
    run["provider_retry_at"] = dispatch["provider_retry_at"].clone();
    run["status"] = dispatch["status"].clone();
    run["error"] = dispatch["error"].clone();
    // No summary was tried, so the run ends as any refused step does and its next one starts
    // from the first model.
    if CatalogBlocked::in_error(error).is_some() && dispatch["status"] != "queued" {
        for field in ["balance_wait", "catalog_refusal", "error_detail"] {
            run[field] = dispatch[field].clone();
        }
        run[state_field] = json!(model_selection::FailoverState::default());
        return Ok(());
    }
    if role == model_selection::ModelRole::Compaction
        && matches!(run["status"].as_str(), Some("failed" | "stopped"))
    {
        let cause = run["error"]
            .as_str()
            .unwrap_or(MODEL_UNREACHABLE)
            .to_owned();
        run["status"] = json!("paused");
        run["provider_recovery"] = Value::Null;
        run["provider_retry_at"] = Value::Null;
        run[state_field] = json!(model_selection::FailoverState::default());
        let detail = dispatch["unreachable_detail"]
            .as_str()
            .or_else(|| operator_detail(&dispatch, &cause))
            .map(str::to_owned);
        run["error"] = json!(format!(
            "{COMPACTION_FAILED}: the Compaction model and its backups could not summarize \
             this chat's history ({cause}). Resume to try again"
        ));
        set_operator_detail(run, detail);
    }
    Ok(())
}
pub fn terminal(status: &str) -> bool {
    matches!(status, "completed" | "cancelled" | "failed")
}
pub fn validate_system_summary_input(
    context: &config::Context,
    selection: &provider::ProviderSelection,
    input: &[Value],
    instructions: &str,
    max_bytes: usize,
) -> Result<()> {
    #[derive(serde::Serialize)]
    struct Envelope<'a> {
        instructions: &'a str,
        tools: [Value; 0],
        input: &'a [Value],
    }
    let envelope = Envelope {
        instructions,
        tools: [],
        input,
    };
    if context_accounting::json_size(&envelope)? > context.ceiling(selection)?.min(max_bytes) {
        return Err(context_assembly::Failure::new(
            "system_summary_input_unavailable",
            "summary_input",
        )
        .into());
    }
    Ok(())
}
impl<
        S: ScopedStorage + super::models::ModelRecords,
        C: config::SchemaCatalog,
        B: Send + Sync,
        A: Send + Sync,
        H: ChatAuthority<S>,
        M: ModuleBindings<S> + Send + Sync,
        X: ModelDiagnostics<S> + AgentPolicy<S>,
    > Runtime<S, C, B, A, H, M, X>
{
    /// Record a failed model call: on the chat's own plan (`role` `None`) or on a pinned
    /// role's plan (System, Compaction). A run that now waits for its payer's balance is listed
    /// first ([`Self::hold_for_balance`]); the caller saves it.
    pub async fn trusted_model_failure(
        &self,
        run: &mut Value,
        error: &anyhow::Error,
        role: Option<model_selection::ModelRole>,
    ) -> Result<()> {
        // Classified before the failure updates the run's retry and backup cursor.
        let health = model_health_failure(run, error, role);
        trusted_model_failure(&self.native, self.store.records(), run, error, role)?;
        self.hold_for_balance(run, error).await?;
        if let Some((target, reason)) = health {
            if let Err(error) = self.models().record_model_failure(&target, reason).await {
                tracing::warn!(%error, "Model health record was not saved");
            }
        }
        Ok(())
    }

    /// Lists `run` among the runs that wait for balance when `error` made it one. Called before
    /// the run is saved, so a crash between the two never leaves a waiting run nobody continues.
    pub async fn hold_for_balance(&self, run: &Value, error: &anyhow::Error) -> Result<()> {
        let Some(blocked) = CatalogBlocked::in_error(error) else {
            return Ok(());
        };
        let store = self.store.records();
        let account = crate::ports::Records::current_user_id(store);
        crate::balance_wait::hold(
            ScopedStorage::application_pool(store),
            account,
            run,
            blocked,
        )
        .await
    }
}

/// [`Runtime::trusted_model_failure`] with the diagnostics observer and store given.
pub fn trusted_model_failure<S, D: ModelDiagnostics<S>>(
    observer: &D,
    store: &S,
    run: &mut Value,
    error: &anyhow::Error,
    role: Option<model_selection::ModelRole>,
) -> Result<()> {
    let cursor = |run: &Value| match role.map(role_fields) {
        Some(Ok((_, state_field))) => run[state_field]["candidate_index"].clone(),
        _ => run["failover_state"]["candidate_index"].clone(),
    };
    let evidence = if observer.provider_enabled(store) {
        let selected = match role {
            Some(role) => role_dispatch_run(run, role)
                .ok()
                .map(|r| r["provider_selection"].clone()),
            None => Some(run["provider_selection"].clone()),
        };
        Some(
            json!({"id":run["id"],"session_id":run["session_id"],"provider_selection":selected,"candidate_index":cursor(run)}),
        )
    } else {
        None
    };
    let before = cursor(run).as_u64().unwrap_or(0);
    // The provider is not at fault, so it gets no failure report.
    let database = webagent_storage::fault::database(error);
    let not_sent = CatalogBlocked::in_error(error).is_some();
    if database {
        tracing::error!("Model call stopped by the app's own database: {error:#}");
    }
    match role {
        Some(role) => role_model_failure(run, role, error)?,
        None => model_failure(run, error)?,
    }
    if database || not_sent {
        return Ok(());
    }
    let action = if cursor(run).as_u64().unwrap_or(0) > before {
        "backup"
    } else if run["status"] == "queued" {
        "retry"
    } else if run["provider_recovery"]["safe_to_resume"] == true {
        "resume_required"
    } else {
        "terminal"
    };
    if let Some(evidence) = evidence {
        observer.failure(store, &evidence, error, action);
    }
    if action == "terminal" {
        observer.provider_stop(store, run, error);
    }
    Ok(())
}

#[cfg(test)]
mod public_note_tests {
    use super::*;
    #[test]
    fn a_stored_raw_note_turns_public_and_public_notes_stay() {
        assert_eq!(
            public_note("Invalid workflow policy; administrator review required"),
            NEEDS_ADMIN
        );
        assert_eq!(
            public_note("Paused after 3 failed attempts: socket closed"),
            NEEDS_ADMIN
        );
        for text in REPLACEMENT_TEXTS {
            assert_eq!(public_note(text), text);
        }
        for known in USER_ERRORS {
            assert_eq!(public_note(known), known);
        }
        assert_eq!(public_note("Retrying (2):"), "Retrying (2):");
    }
}
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    /// Lasting refusals stop at once; a passing one waits, counting from its first refusal,
    /// and stops after the expiry; access restored in between clears the count (the caller
    /// drops `refused_since` when the run starts).
    fn a_refused_queued_run_stops_or_waits() {
        use webagent_access::authority::Refusal;
        assert_eq!(
            refused_run(Refusal::AccessLost, None, 100, 86_400),
            RefusedRun::Stop(ACCESS_LOST)
        );
        assert_eq!(
            refused_run(Refusal::AgentGone, None, 100, 86_400),
            RefusedRun::Stop(AGENT_GONE)
        );
        assert_eq!(
            refused_run(Refusal::Passing, None, 1_000, 86_400),
            RefusedRun::Wait { since: 1_000 }
        );
        assert_eq!(
            refused_run(Refusal::Passing, Some(1_000), 1_000 + 86_399, 86_400),
            RefusedRun::Wait { since: 1_000 }
        );
        assert_eq!(
            refused_run(Refusal::Passing, Some(1_000), 1_000 + 86_400, 86_400),
            RefusedRun::Stop(ACCESS_LOST)
        );
        // Restored in between: the count starts again from the next refusal.
        assert_eq!(
            refused_run(Refusal::Passing, None, 1_000 + 90_000, 86_400),
            RefusedRun::Wait {
                since: 1_000 + 90_000
            }
        );
    }

    #[test]
    /// Chat users read the action they can take; setup and internal causes stay with operators.
    fn public_error_hides_internal_causes() {
        assert_eq!(
            public_error("Invalid workflow policy; administrator review required"),
            NEEDS_ADMIN
        );
        assert_eq!(
            public_error("Paused after 3 failed attempts: socket closed"),
            NEEDS_ADMIN
        );
        assert_eq!(public_error(MODEL_UNREACHABLE), MODEL_UNREACHABLE);
        assert_eq!(
            public_error("This run reached its limit of 40 steps"),
            "This run reached its limit of 40 steps"
        );
        assert_eq!(
            public_error("Retrying (1 of 3 attempts failed): worker socket closed"),
            "Retrying (1 of 3 attempts failed)"
        );
        assert_eq!(
            public_error("Transient provider failure; bounded retry: HTTP 503"),
            "The model did not answer; a retry is scheduled"
        );
        assert_eq!(
            public_error("Provider still failing; resuming automatically in 60 s: HTTP 503"),
            "The model did not answer; an automatic resume is scheduled"
        );
        assert_eq!(public_error("Cancelled by user"), "Cancelled by user");
        assert!(!needs_admin("Cancelled by user"));
        assert!(needs_admin(MODEL_UNREACHABLE));
        assert!(!needs_admin("Access changed; run stopped"));
        assert_eq!(
            contact_administrator(Some("ops@example.com")),
            "Contact the administrator at ops@example.com."
        );
        assert_eq!(contact_administrator(None), "Contact the administrator.");
    }

    /// #537: a busy database before a model call is sent queues the call again with a pause, three
    /// times at most, without using up the call's attempts or the model's own retries; then the
    /// run stops, resumable, and never says the model is unreachable.
    #[test]
    fn a_busy_database_before_the_call_is_waited_out_then_named() {
        let error = anyhow::Error::from(sqlx::Error::PoolTimedOut);
        let mut run = json!({"id":"r","status":"running","attempt":1,"uncertain":false});
        for (index, wait) in DATABASE_WAITS.iter().enumerate() {
            run["attempt"] = json!(1);
            let before = now();
            assert!(retry_busy_database(&mut run, &error, true));
            assert_eq!(run["status"], "queued");
            assert_eq!(run["attempt"], 0);
            assert!(run["provider_retry_at"].as_u64().unwrap() >= before + wait);
            let item = &run["_activity_items"][index]["item"];
            assert_eq!(item["type"], "retry_scheduled");
            assert_eq!(
                (&item["attempt"], &item["of"]),
                (&json!(index + 1), &json!(3))
            );
            assert_eq!(
                public_error(run["error"].as_str().unwrap()),
                "The app's database is busy; a retry is scheduled"
            );
        }
        assert!(run["failover_state"].is_null());
        assert!(retry_busy_database(&mut run, &error, true));
        assert_eq!(run["status"], "stopped");
        assert_eq!(run["error"], DATABASE_BUSY);
        assert_eq!(run["provider_recovery"]["safe_to_resume"], true);
        assert!(run["provider_retry_at"].is_null());
        assert!(operator_detail(&run, DATABASE_BUSY)
            .unwrap()
            .contains("pool timed out"));
        // A resumed run has its retries back, and an answered call clears both.
        assert!(retry_busy_database(&mut run, &error, false));
        assert_eq!(
            (&run["status"], &run["database_retries"]),
            (&json!("queued"), &json!(1))
        );
        retry_answered(&mut run);
        assert!(run["error"].is_null() && run.get("database_retries").is_none());
    }

    /// Only a shortage is retried, and never while a tool call's outcome is uncertain.
    #[test]
    fn other_failures_before_the_call_are_left_to_the_model_policy() {
        let run = json!({"id":"r","status":"running","attempt":1});
        for error in [
            anyhow::Error::from(sqlx::Error::PoolClosed),
            anyhow!("Pinned model selection mismatch"),
        ] {
            let mut left = run.clone();
            assert!(!retry_busy_database(&mut left, &error, true));
            assert_eq!(left, run);
        }
        let mut uncertain = json!({"id":"r","status":"running","attempt":1,"uncertain":true});
        let busy = anyhow::Error::from(sqlx::Error::PoolTimedOut);
        assert!(!retry_busy_database(&mut uncertain, &busy, true));
        assert_eq!(uncertain["attempt"], 1);
    }

    /// #537: a database failure where the call may have been sent ends the run without a retry
    /// and is named as the database's, for the chat's own model and for a role's.
    #[test]
    fn a_database_failure_during_a_model_call_never_blames_the_model() {
        let busy = anyhow::Error::from(sqlx::Error::PoolTimedOut);
        let mut run = json!({"id":"r","status":"running","attempt":1});
        model_failure(&mut run, &busy).unwrap();
        assert_eq!(
            (&run["status"], &run["error"]),
            (&json!("failed"), &json!(DATABASE_BUSY))
        );
        assert!(run["_activity_items"].is_null() && run["last_model_error"].is_null());
        assert_eq!(public_error(DATABASE_BUSY), DATABASE_BUSY);
        assert!(!needs_admin(DATABASE_BUSY));
        let mut broken = json!({"id":"r","status":"running","attempt":1});
        model_failure(&mut broken, &sqlx::Error::PoolClosed.into()).unwrap();
        assert_eq!(broken["error"], DATABASE_FAILED);
        assert!(needs_admin(DATABASE_FAILED));
        let mut fold = compaction_run();
        let cursor = fold["compaction_failover_state"].clone();
        role_model_failure(&mut fold, model_selection::ModelRole::Compaction, &busy).unwrap();
        assert_eq!(
            (&fold["status"], &fold["error"]),
            (&json!("paused"), &json!(DATABASE_BUSY))
        );
        assert_eq!(fold["compaction_failover_state"], cursor);
    }

    /// A failure of a person's own provider ends the run without an issue for administrators; the
    /// app's own failure on such a run is still filed.
    #[test]
    fn an_own_providers_failure_is_marked_as_filed() {
        let refused = webagent_models::transport::typed_failure(
            model_selection::FailureKind::InvalidCredentials,
            false,
            "refused",
        );
        let ended = |provider: &str, error: &anyhow::Error| {
            let mut run = json!({"id":"r","status":"running","attempt":1,
                "provider_selection":{"provider":provider,"model":"m"}});
            model_failure(&mut run, error).unwrap();
            assert_eq!(run["status"], "failed", "{run}");
            run["failure_filed"] == true
        };
        assert!(ended("custom", &refused));
        assert!(!ended("openrouter", &refused));
        assert!(!ended("custom", &sqlx::Error::PoolClosed.into()));
    }

    /// A run with a Compaction plan of two models, pinned as admission pins it.
    fn compaction_run() -> Value {
        let candidate = |entry: &str, model: &str| {
            json!({"entry_id":entry,"entry_revision":1,"connection_id":"c",
                "connection_revision":1,"credential_ref":"cred","transport":"deepseek",
                "upstream_model":model})
        };
        json!({"id":"r","session_id":"s","agent_id":"a","status":"running","phase":"compacting",
            "failover_state":model_selection::FailoverState::default(),
            "compaction_selection_plan":{"version":2,"agent_id":"a","owner_id":"o",
                "role":"compaction","candidates":[candidate("one","m-one"),candidate("two","m-two")]},
            "compaction_failover_state":model_selection::FailoverState::default()})
    }

    /// A fold fails over along Compaction's own cursor; once it and every backup have failed,
    /// the run pauses naming Compaction and a resume starts again from its first model (D12).
    /// Without a Compaction plan the pause names the missing model (D8).
    #[test]
    fn a_compaction_failing_on_every_model_pauses_and_resumes_from_the_first() {
        let mut run = compaction_run();
        let compaction = model_selection::ModelRole::Compaction;
        assert_eq!(
            role_dispatch_run(&run, compaction).unwrap()["provider_selection"]["model"],
            "m-one"
        );
        let error = webagent_models::transport::typed_failure(
            model_selection::FailureKind::ModelUnavailable,
            false,
            "unavailable",
        );
        role_model_failure(&mut run, compaction, &error).unwrap();
        assert_eq!(run["status"], "queued");
        assert_eq!(run["compaction_failover_state"]["candidate_index"], 1);
        assert_eq!(run["failover_state"]["candidate_index"], 0);
        role_model_failure(&mut run, compaction, &error).unwrap();
        let paused = run["error"].as_str().unwrap().to_owned();
        assert_eq!(run["status"], "paused");
        assert!(paused.starts_with(COMPACTION_FAILED), "{paused}");
        assert_eq!(public_error(&paused), paused);
        assert_eq!(run["compaction_failover_state"]["candidate_index"], 0);
        assert!(run["provider_recovery"].is_null());
        run["compaction_selection_plan"] = Value::Null;
        let missing = role_dispatch_run(&run, compaction).unwrap_err().to_string();
        assert_eq!(missing, COMPACTION_REQUIRED);
        assert_eq!(public_error(&missing), missing);
    }

    /// Once the Compaction models are used up the chat's own model writes the summary, without
    /// waiting for them; a refusal for size or a cut answer is tried in pieces first.
    #[test]
    fn a_failed_compaction_goes_on_with_pieces_or_the_chats_own_model() {
        use model_selection::FailureKind::*;
        let compaction = model_selection::ModelRole::Compaction;
        let fail = |run: &mut Value, kind| {
            let error = webagent_models::transport::typed_failure(kind, false, "failed");
            role_model_failure(run, compaction, &error).unwrap();
        };
        let with_chat_model = |entry: &str| {
            let mut run = compaction_run();
            run["selection_plan"] = json!({"candidates":[{"entry_id":entry}]});
            run["provider_selection"] = json!({"provider":"deepseek","model":"m-chat"});
            run
        };
        for (kind, takeover) in [
            (ModelUnavailable, json!(TAKEOVER_RUNNING)),
            (QuotaExhausted, json!(TAKEOVER_RUNNING)),
            (ContextLimit, json!(TAKEOVER_PIECES)),
            (Protocol, json!(TAKEOVER_PIECES)),
            (PolicyRejected, Value::Null),
            (Cancelled, Value::Null),
        ] {
            let mut run = with_chat_model("chat");
            fail(&mut run, kind);
            if matches!(kind, ModelUnavailable | QuotaExhausted) {
                assert!(run["compaction_takeover"].is_null(), "the backup is next");
                assert_eq!(run["compaction_failover_state"]["candidate_index"], 1);
                fail(&mut run, kind);
            }
            assert_eq!(run["compaction_takeover"], takeover, "{kind:?}");
            let status = if takeover.is_null() {
                "paused"
            } else {
                "queued"
            };
            assert_eq!(run["status"], status, "{kind:?}");
            assert_eq!(run["compaction_failover_state"]["candidate_index"], 0);
        }
        // A summary the model declined to write goes on in pieces too.
        let mut run = with_chat_model("chat");
        let declined = webagent_models::transport::typed_failure(
            PolicyRejected,
            true,
            webagent_models::transport::ANSWER_REFUSED,
        );
        role_model_failure(&mut run, compaction, &declined).unwrap();
        assert_eq!(run["compaction_takeover"], TAKEOVER_PIECES);
        assert_eq!(run["status"], "queued");
        // A temporary failure keeps its retries and the backup, but not the wait after them.
        let mut run = with_chat_model("chat");
        let mut calls = 0;
        while run["compaction_takeover"].is_null() {
            calls += 1;
            assert!(calls < 20, "the chat's model never takes over");
            fail(&mut run, Transient);
            assert_eq!(run["status"], "queued");
        }
        assert!(calls > 2);
        assert_eq!(run["compaction_takeover"], TAKEOVER_RUNNING);
        assert_eq!(run["auto_resumes"].as_u64().unwrap_or(0), 0);
        // The chat's own model is one of those that failed: nothing else is left to ask.
        let mut run = with_chat_model("two");
        fail(&mut run, ModelUnavailable);
        fail(&mut run, ModelUnavailable);
        assert!(run["compaction_takeover"].is_null());
        assert_eq!(run["status"], "paused");
    }

    /// A running answer whose plan holds catalog models ("cloud", "spare") and own ones.
    fn answering_run(entries: &[&str], index: usize) -> Value {
        let candidate = |entry: &str| {
            let mut one = json!({"entry_id":entry,"entry_revision":1,"connection_id":"c",
                "connection_revision":1,"credential_ref":"cred","transport":"deepseek",
                "upstream_model":entry});
            if ["cloud", "spare"].contains(&entry) {
                one["platform"] = json!({"publication_revision":1,"credential_generation":"one",
                    "entry":{"id":entry,"display_name":entry,"upstream_model":entry,
                        "transport":"deepseek","capabilities":["text"]}});
            }
            one
        };
        let candidates: Vec<Value> = entries.iter().map(|entry| candidate(entry)).collect();
        let mut state = json!(model_selection::FailoverState::default());
        state["candidate_index"] = json!(index);
        json!({"id":"r","session_id":"s","agent_id":"a","status":"running","attempt":1,
            "provider_selection":{"provider":"deepseek","model":entries[index]},
            "selection_plan":{"version":2,"agent_id":"a","owner_id":"o","candidates":candidates},
            "failover_state":state})
    }

    /// A catalog model the owner's switch refuses gives way to the next own model of the plan,
    /// also an earlier one a chat left without a failure, and never to another catalog model.
    #[test]
    fn a_blocked_catalog_model_gives_way_to_an_own_one() {
        let blocked = blocked(true, CatalogReason::UsedUp).error();
        for (entries, index, next) in [
            (vec!["cloud", "spare", "mine"], 0, 2),
            (vec!["mine", "cloud"], 1, 0),
        ] {
            let mut run = answering_run(&entries, index);
            let saved = run["selection_plan"].clone();
            model_failure(&mut run, &blocked).unwrap();
            assert_eq!(run["status"], "queued", "{entries:?}");
            assert_eq!(run["failover_state"]["candidate_index"], next);
            assert_eq!(run["selection_plan"], saved, "the plan's order stays");
            assert_eq!(run["attempt"], 0, "no retry is used up");
            assert!(run["error"].is_null());
        }
    }

    /// On the built-in Designer an own model can be refused instead, while the person's plan pays
    /// catalog models: the run moves to one, passing over other own models.
    #[test]
    fn a_refused_own_model_gives_way_to_a_catalog_one() {
        let blocked = blocked(true, CatalogReason::AdminsOnly).error();
        for (entries, index, next) in [
            (vec!["mine", "other", "cloud"], 0, 2),
            (vec!["cloud", "mine"], 1, 0),
        ] {
            let mut run = answering_run(&entries, index);
            model_failure(&mut run, &blocked).unwrap();
            assert_eq!(run["status"], "queued", "{entries:?}");
            assert_eq!(run["failover_state"]["candidate_index"], next);
            assert_eq!(run["attempt"], 0, "no retry is used up");
            // That one refused as well: the run ends and does not swing between the two.
            let mut calls = 1;
            while run["status"] == "queued" {
                calls += 1;
                assert!(calls <= 5, "{entries:?} never ends");
                model_failure(&mut run, &blocked).unwrap();
            }
            assert_eq!(run["status"], "stopped");
            assert_eq!(run["error"], READER_TEXT);
            assert_eq!(run["provider_recovery"]["safe_to_resume"], true);
        }
        let mut alone = answering_run(&["mine", "other"], 0);
        model_failure(&mut alone, &blocked).unwrap();
        assert_eq!(alone["status"], "stopped");
        let detail = operator_detail(&alone, READER_TEXT).unwrap();
        assert!(detail.contains("mine is connected by the agent's owner"));
    }

    /// A catalog model closed to its payer gives way to any other model of the plan, catalog ones
    /// included; one of those refused for the balance then waits for it, and does not come back.
    #[test]
    fn a_closed_catalog_model_gives_way_to_any_other() {
        let closed = blocked(true, CatalogReason::AdminsOnly).error();
        let used_up = blocked(true, CatalogReason::UsedUp).error();
        let mut run = answering_run(&["cloud", "spare"], 0);
        model_failure(&mut run, &closed).unwrap();
        assert_eq!(run["status"], "queued");
        assert_eq!(run["failover_state"]["candidate_index"], 1);
        assert_eq!(run["attempt"], 0, "no retry is used up");
        let mut waits = run.clone();
        model_failure(&mut waits, &used_up).unwrap();
        assert_eq!(waits["status"], "paused");
        assert_eq!(waits["balance_wait"]["reason"], "UsedUp");
        model_failure(&mut run, &closed).unwrap();
        assert_eq!(run["status"], "stopped");
        assert_eq!(run["catalog_refusal"]["reason"], "AdminsOnly");
        let detail = operator_detail(&run, READER_TEXT).unwrap();
        assert!(
            detail.contains("spare is for administrators only"),
            "{detail}"
        );
    }

    fn blocked(owner: bool, reason: CatalogReason) -> CatalogBlocked {
        CatalogBlocked {
            owner,
            reason,
            payer: "o".into(),
            above_free: false,
        }
    }

    /// With no own model left the run waits with the neutral sentence, for whoever asked, and
    /// only its mark holds the reason. What nobody could continue stops or ends instead: a model
    /// for administrators only, a tool effect to settle first, one tool call of an outside agent
    /// and a hidden Chat designer run.
    #[test]
    fn a_blocked_run_waits_unless_nothing_could_continue_it() {
        for owner in [true, false] {
            let mut run = answering_run(&["cloud", "spare"], 0);
            run["limit_waits"] = json!(1);
            run["limit_wait"] = json!(1);
            model_failure(&mut run, &blocked(owner, CatalogReason::UsedUp).error()).unwrap();
            assert_eq!(run["status"], "paused");
            assert_eq!(run["error"], READER_TEXT);
            assert_eq!(run["provider_recovery"]["safe_to_resume"], true);
            assert_eq!(run["balance_wait"]["wait"], 2);
            assert_eq!(run["balance_wait"]["reason"], "UsedUp");
            assert_eq!(run["balance_wait"]["owner"], owner);
            assert!(run.get("limit_wait").is_none(), "never both");
            let detail = operator_detail(&run, READER_TEXT).unwrap();
            assert!(detail.starts_with("The agent owner's plan or balance"));
            retry_answered(&mut run);
            assert!(run.get("balance_wait").is_none());
            assert_eq!(run["push_resumed"], 2);
            assert_eq!(run["push_resumed_payer"], owner);
            retry_answered(&mut run);
            assert!(run.get("push_resumed").is_none());
            assert!(run.get("push_resumed_payer").is_none());
        }
        let ended = |change: Value, reason| {
            let mut run = answering_run(&["cloud"], 0);
            for (field, value) in change.as_object().unwrap() {
                run[field] = value.clone();
            }
            model_failure(&mut run, &blocked(true, reason).error()).unwrap();
            assert_eq!(run["error"], READER_TEXT);
            assert!(run["balance_wait"].is_null(), "{change}");
            assert_eq!(run["catalog_refusal"]["owner"], true);
            run
        };
        let stopped = ended(json!({}), CatalogReason::AdminsOnly);
        assert_eq!(stopped["status"], "stopped");
        assert_eq!(stopped["provider_recovery"]["safe_to_resume"], true);
        let unsettled = ended(json!({"uncertain":true}), CatalogReason::UsedUp);
        assert_eq!(unsettled["status"], "stopped");
        assert!(unsettled["provider_recovery"].is_null());
        let call = ended(json!({"outside":{"kind":"call"}}), CatalogReason::UsedUp);
        assert_eq!(call["status"], "stopped");
        let hidden = ended(json!({"designer_hidden":true}), CatalogReason::NotIncluded);
        assert_eq!(hidden["status"], "failed");
        // The Designer's operator reads whose balance it is.
        let mut designer = answering_run(&["cloud"], 0);
        designer["agent_id"] = json!(webagent_configuration::designer::AGENT);
        model_failure(&mut designer, &blocked(true, CatalogReason::UsedUp).error()).unwrap();
        let detail = operator_detail(&designer, READER_TEXT).unwrap();
        assert!(detail.contains("the person using this agent"), "{detail}");
        // A provider that really is unavailable keeps the ordinary rules.
        let mut other = answering_run(&["cloud", "mine"], 0);
        let error = webagent_models::transport::typed_failure(
            model_selection::FailureKind::ModelUnavailable,
            false,
            "unavailable",
        );
        assert!(!catalog_stop(&mut other, &error));
        assert_eq!(other["status"], "running");
    }

    /// A compaction the switch refuses waits with the clear text, not a failed-summary one. The
    /// numbers of its waits rise, also after a summary that failed for another reason.
    #[test]
    fn a_blocked_compaction_waits_with_the_clear_text_and_a_new_number() {
        let mut run = compaction_run();
        let compaction = model_selection::ModelRole::Compaction;
        // Both of its models are catalog models.
        run["compaction_selection_plan"]["candidates"] =
            answering_run(&["cloud", "spare"], 0)["selection_plan"]["candidates"].clone();
        let blocked = blocked(false, CatalogReason::UsedUp).error();
        for wait in [1, 2] {
            run["status"] = json!("running");
            role_model_failure(&mut run, compaction, &blocked).unwrap();
            assert_eq!(run["status"], "paused");
            assert_eq!(run["error"], READER_TEXT);
            assert_eq!(run["balance_wait"]["wait"], wait);
            assert_eq!(run["provider_recovery"]["safe_to_resume"], true);
            assert_eq!(run["compaction_failover_state"]["candidate_index"], 0);
            assert!(operator_detail(&run, READER_TEXT).is_some());
            let other = webagent_models::transport::typed_failure(
                model_selection::FailureKind::ModelUnavailable,
                false,
                "unavailable",
            );
            role_model_failure(&mut run, compaction, &other).unwrap();
            assert_eq!(run["limit_waits"], wait);
        }
        begin_limit_wait(&mut run);
        assert_eq!(run["limit_wait"], 3);
        assert!(run.get("balance_wait").is_none());
    }

    /// A retried call that answers leaves no "retrying" error on a run that then completes
    /// (session f77e6ec7, 12-02); any other error stays.
    #[test]
    fn an_answered_retry_clears_only_its_own_error() {
        for queued in [
            "Transient provider failure; bounded retry: Bridge client stopped responding",
            "Provider still failing; resuming automatically in 60 s: HTTP 503",
        ] {
            let mut run = json!({"error": queued});
            retry_answered(&mut run);
            assert!(run["error"].is_null(), "{queued}");
        }
        for kept in ["Cancelled by user", MODEL_UNREACHABLE, CONTEXT_LIMIT] {
            let mut run = json!({"error": kept});
            retry_answered(&mut run);
            assert_eq!(run["error"], kept);
        }
    }

    /// The operator detail of a repeated tool call id (long chat fault, 12-02) belongs to its
    /// exact error; chat readers still see the administrator notice.
    #[test]
    fn operator_detail_follows_its_exact_error() {
        let error = "Tool result context paused: Ambiguous tool-result call identity";
        let mut run = json!({"error": error});
        set_operator_detail(
            &mut run,
            Some("the model reused tool call id \"call_0\"".into()),
        );
        assert_eq!(
            operator_detail(&run, error),
            Some("the model reused tool call id \"call_0\"")
        );
        assert_eq!(public_error(run["error"].as_str().unwrap()), NEEDS_ADMIN);
        run["error"] = json!("Another error");
        assert_eq!(operator_detail(&run, "Another error"), None);
        set_operator_detail(&mut run, None);
        assert!(run.get("error_detail").is_none());
    }

    /// A retry row names the model, provider and route that failed, the failure class, which
    /// model call it was and how long it ran, beside the wait already recorded.
    #[test]
    fn a_retry_row_names_the_failed_model_route_and_duration() {
        let mut run = json!({
            "id":"r","session_id":"s","agent_id":"a","status":"running",
            "attempt":1,"attempt_started_at":crate::now() - 700,
            "provider_selection":{"provider":"opencode_bridge","model":"opencode-go/deepseek-v4.1-flash"},
            "selection_plan":{"version":2,"agent_id":"a","owner_id":"o",
                "candidates":[{"entry_id":"e","entry_revision":1,"connection_id":"c",
                    "connection_revision":1,"credential_ref":"cred","transport":"opencode_bridge",
                    "upstream_model":"opencode-go/deepseek-v4.1-flash","bridge_route":"opencode"}]},
            "failover_state":model_selection::FailoverState::default()});
        let error = webagent_models::transport::typed_failure(
            model_selection::FailureKind::Transient,
            false,
            "Model unavailable: opencode-go/deepseek-v4.1-flash",
        );
        model_failure(&mut run, &error).unwrap();
        let item = &run["_activity_items"][0]["item"];
        assert_eq!(item["type"], "retry_scheduled");
        assert_eq!(item["model"], "opencode-go/deepseek-v4.1-flash");
        assert_eq!(item["provider"], "opencode_bridge");
        assert_eq!(item["route"], "opencode");
        assert_eq!(item["reason"], "transient");
        assert_eq!(item["call"], 1);
        assert!(item["elapsed_seconds"].as_u64().unwrap() >= 700);
    }

    /// #795: an answer the model declined says so, never that the model is unreachable; the
    /// operator's row stays. Another policy refusal (a key without rights) keeps its text.
    #[test]
    fn a_declined_answer_says_so() {
        let stopped = |detail: &str| {
            let mut run = json!({"id":"r","session_id":"s","agent_id":"a","status":"running",
                "provider_selection":{"provider":"anthropic_api","model":"m"},
                "selection_plan":{"version":2,"agent_id":"a","owner_id":"o",
                    "candidates":[{"entry_id":"e","entry_revision":1,"connection_id":"c",
                        "connection_revision":1,"credential_ref":"cred",
                        "transport":"anthropic_api","upstream_model":"m"}]},
                "failover_state":model_selection::FailoverState::default()});
            let error = webagent_models::transport::typed_failure(
                model_selection::FailureKind::PolicyRejected,
                true,
                detail,
            );
            model_failure(&mut run, &error).unwrap();
            assert_eq!(run["status"], "failed", "{run}");
            assert!(run["unreachable_detail"].is_string());
            run["error"].as_str().unwrap().to_owned()
        };
        let declined = stopped(webagent_models::transport::ANSWER_REFUSED);
        assert_eq!(declined, MODEL_REFUSED);
        assert_eq!(public_error(&declined), MODEL_REFUSED);
        assert!(!needs_admin(&declined));
        assert!(unreachable_class(&declined));
        assert_eq!(stopped("Provider HTTP 403"), MODEL_UNREACHABLE);
    }

    /// A hidden Chat designer chat never waits for a bridge client to come back: its run ends at
    /// once, so the person's page unlocks and keeps their text.
    #[test]
    fn a_hidden_designer_run_ends_at_once_instead_of_resuming() {
        let mut run = json!({
            "id":"r","session_id":"s","agent_id":"a","status":"running","designer_hidden":true,
            "provider_selection":{"provider":"opencode_bridge","model":"opencode/big-pickle"},
            "selection_plan":{"version":2,"agent_id":"a","owner_id":"o",
                "candidates":[{"entry_id":"e","entry_revision":1,"connection_id":"c",
                    "connection_revision":1,"credential_ref":"cred","transport":"opencode_bridge",
                    "upstream_model":"opencode/big-pickle","bridge_route":"opencode"}]},
            "failover_state":model_selection::FailoverState::default()});
        let error = webagent_models::transport::offline_failure(
            "Bridge client offline: this model is pinned to localhost, which is not connected",
        );
        model_failure(&mut run, &error).unwrap();
        assert_eq!(run["status"], "failed", "{run}");
        assert!(run["provider_retry_at"].is_null());
        assert!(run["offline_resumes"].is_null());
        assert!(run["auto_resumes"].is_null());
        assert_eq!(run["failure_filed"], true, "nothing for the tracker");
    }

    /// A pinned bridge model whose client went offline resumes on its own short schedule
    /// (30 s, 2 min, 5 min), the row naming the attempt, and the budget is counted per run.
    /// Once it is spent the generic auto-resume takes over once, then the run stops with a
    /// recovery marker a human resume can use.
    #[test]
    fn an_offline_client_resumes_on_its_own_short_schedule() {
        let mut run = json!({
            "id":"r","session_id":"s","agent_id":"a","status":"running",
            "provider_selection":{"provider":"opencode_bridge","model":"opencode/big-pickle"},
            "selection_plan":{"version":2,"agent_id":"a","owner_id":"o",
                "candidates":[{"entry_id":"e","entry_revision":1,"connection_id":"c",
                    "connection_revision":1,"credential_ref":"cred","transport":"opencode_bridge",
                    "upstream_model":"opencode/big-pickle","bridge_route":"opencode"}]},
            "failover_state":model_selection::FailoverState::default()});
        let error = webagent_models::transport::offline_failure(
            "Bridge client offline: this model is pinned to localhost, which is not connected",
        );
        model_failure(&mut run, &error).unwrap();
        assert_eq!(run["status"], "queued");
        assert_eq!(run["offline_resumes"], 1);
        let item = &run["_activity_items"][0]["item"];
        assert_eq!(item["type"], "retry_scheduled");
        assert_eq!(item["offline"], true);
        assert_eq!(item["auto_resume"], true);
        assert_eq!(item["backup"], false);
        assert_eq!(item["attempt"], 1);
        assert_eq!(item["of"], 3);
        assert_eq!(item["reason"], "model_unavailable");
        assert!((30..=37).contains(&item["wait_seconds"].as_u64().unwrap()));
        let waiting = run["error"].as_str().unwrap().to_owned();
        assert!(
            waiting.starts_with(
                "Bridge client offline; waiting for a paired client to return; retrying in"
            ),
            "{waiting}"
        );
        assert_eq!(
            public_error(&waiting),
            "No client for this model is connected; the run retries automatically"
        );
        // The second and third offline resumes use the schedule's longer waits.
        model_failure(&mut run, &error).unwrap();
        let item = &run["_activity_items"][1]["item"];
        assert_eq!(item["attempt"], 2);
        assert!((120..=150).contains(&item["wait_seconds"].as_u64().unwrap()));
        model_failure(&mut run, &error).unwrap();
        assert_eq!(run["offline_resumes"], 3);
        // A fourth failure falls to the generic auto-resume: one resume after 180 s.
        model_failure(&mut run, &error).unwrap();
        let item = &run["_activity_items"][3]["item"];
        assert_eq!(item["offline"], false);
        assert_eq!(item["auto_resume"], true);
        assert_eq!(item["wait_seconds"], 180);
        assert_eq!(run["auto_resumes"], 1);
        // After that the run stops, carrying the recovery marker a human resume uses.
        model_failure(&mut run, &error).unwrap();
        assert_eq!(run["status"], "stopped");
        assert_eq!(run["provider_recovery"]["safe_to_resume"], true);
        assert!(run["provider_retry_at"].is_null());
        assert_eq!(run["error"], MODEL_UNAVAILABLE);
        // The operator's unreachable row counts the offline budget beside the rest.
        let unreachable = run["_activity_items"]
            .as_array()
            .unwrap()
            .iter()
            .find(|entry| entry["item"]["type"] == "model_unreachable")
            .map(|entry| entry["item"]["detail"].as_str().unwrap().to_owned())
            .unwrap();
        assert!(
            unreachable.contains("offline client resumes 3 of 3"),
            "{unreachable}"
        );
        // A run whose offline budget was reset (a human resume) starts the schedule again.
        run["offline_resumes"] = json!(0);
        run["status"] = json!("running");
        model_failure(&mut run, &error).unwrap();
        assert_eq!(run["offline_resumes"], 1);
    }

    /// A bridge usage limit with no backup left waits until the reported reset plus a margin
    /// that doubles on each wait (2 min first), or on a fallback schedule when no reset time is
    /// known, at most eight times, when the model allows it; otherwise it stops as before.
    #[test]
    fn a_usage_limit_waits_for_its_reset_when_allowed() {
        let quota_run = |enabled: bool| {
            let policy = webagent_models::backup_policy::BackupPolicy::default();
            json!({
                "id":"r","session_id":"s","agent_id":"a","status":"running",
                "provider_selection":{"provider":"claude_bridge","model":"claude-opus-5-5"},
                "selection_plan":{"version":2,"agent_id":"a","owner_id":"o",
                    "backup_policy":policy,
                    "candidates":[{"entry_id":"e","entry_revision":1,"connection_id":"c",
                        "connection_revision":1,"credential_ref":"cred","transport":"claude_bridge",
                        "upstream_model":"claude-opus-5-5","bridge_route":"claude",
                        "auto_resume_on_usage_reset":enabled}]},
                "failover_state":model_selection::FailoverState::default()})
        };
        let reset = crate::now() + 3600;
        let error = webagent_models::transport::quota_failure_until(
            "Bridge provider usage limit reached: limit",
            None,
            Some(reset),
        );
        let mut run = quota_run(true);
        model_failure(&mut run, &error).unwrap();
        assert_eq!(run["status"], "queued");
        assert_eq!(run["usage_resets"], 1);
        assert_eq!(run["usage_resume"], true);
        let item = &run["_activity_items"][0]["item"];
        assert_eq!(item["usage_reset"], true);
        assert_eq!(item["auto_resume"], true);
        let wait = item["wait_seconds"].as_u64().unwrap();
        assert!((3715..=3720).contains(&wait), "{wait}");
        let at = run["provider_retry_at"].as_u64().unwrap();
        assert!((reset + 115..=reset + 121).contains(&at), "{at}");
        let waiting = run["error"].as_str().unwrap().to_owned();
        assert!(waiting.starts_with("Usage limit reached"), "{waiting}");
        assert_eq!(
            public_error(&waiting),
            "The model's usage limit is reached; the run resumes automatically after it resets"
        );
        // A limit still in force at the reset waits again with a doubled margin (here the
        // reset has passed), up to eight waits; the ninth failure stops the run.
        let passed = webagent_models::transport::quota_failure_until(
            "Bridge provider usage limit reached: limit",
            None,
            Some(crate::now() - 60),
        );
        model_failure(&mut run, &passed).unwrap();
        assert_eq!(run["usage_resets"], 2);
        assert_eq!(run["status"], "queued");
        let wait = run["_activity_items"][1]["item"]["wait_seconds"]
            .as_u64()
            .unwrap();
        assert_eq!(wait, 240);
        for _ in 2..8 {
            model_failure(&mut run, &passed).unwrap();
            assert_eq!(run["status"], "queued");
        }
        assert_eq!(run["usage_resets"], 8);
        model_failure(&mut run, &passed).unwrap();
        assert_eq!(run["status"], "failed");
        assert!(run["provider_retry_at"].is_null());
        // Off by default: the same failure stops at once.
        let mut off = quota_run(false);
        model_failure(&mut off, &error).unwrap();
        assert_eq!(off["status"], "failed");
        // Off: no reason row, since nothing was allowed to wait.
        assert!(off["_activity_items"].as_array().is_none_or(|items| items
            .iter()
            .all(|entry| entry["item"]["type"] != "usage_reset_unscheduled")));
        // A reset further away than the longest wait, or none reported, is not waited for.
        let far = webagent_models::transport::quota_failure_until(
            "Bridge provider usage limit reached: limit",
            None,
            Some(crate::now() + 30 * 24 * 3600),
        );
        let mut run = quota_run(true);
        model_failure(&mut run, &far).unwrap();
        assert_eq!(run["status"], "failed");
        let unknown = webagent_models::transport::quota_failure_until(
            "Bridge provider usage limit reached: limit",
            None,
            None,
        );
        // No reset time: wait 15 min, then 30, then hourly.
        let mut run = quota_run(true);
        let mut waits = Vec::new();
        for index in 0..4 {
            model_failure(&mut run, &unknown).unwrap();
            assert_eq!(run["status"], "queued");
            waits.push(run["_activity_items"][index]["item"]["wait_seconds"].clone());
        }
        assert_eq!(
            waits,
            vec![json!(900), json!(1800), json!(3600), json!(3600)]
        );
    }

    /// A usage-limit wait that cannot be scheduled names the first check that stopped it.
    #[test]
    fn an_unscheduled_usage_wait_names_its_reason() {
        assert_eq!(
            usage_reset_refusal(true, true, 2),
            "a reply had already started"
        );
        assert_eq!(
            usage_reset_refusal(false, true, 0),
            "a tool's effect is uncertain"
        );
        assert_eq!(
            usage_reset_refusal(false, false, 8),
            "all eight waits are used up"
        );
        assert_eq!(
            usage_reset_refusal(false, false, 0),
            "the reset is more than 8 days away"
        );
        let mut run = json!({});
        usage_resumed_activity(&mut run, 3, json!("seg-1"), true);
        let item = &run["_activity_items"][0]["item"];
        assert_eq!(item["type"], "usage_resumed");
        assert_eq!(item["revision"], 3);
        assert_eq!(item["fold"], "seg-1");
        assert_eq!(item["waited_for_summary"], true);
    }
}
