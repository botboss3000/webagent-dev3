//! The Administrator tool handlers. The root has already checked that the run belongs to
//! the session and routed Source Control adapter calls elsewhere.
use crate::find_log;
use crate::{trusted, AdministrationHost};
use anyhow::{anyhow, bail, Result};
use serde_json::{json, Value};
use std::time::Duration;
use tokio_util::sync::CancellationToken;
use webagent_administration::arguments;
use webagent_administration::find_ranking::Ranking;
use webagent_administration::tools::{
    authority_for, bound_status, drop_unknown_fields, renews, then_release,
};
use webagent_host_core::digest;

/// A hint belongs only on a refusal whose own text carries the phrase: a successful
/// read or write may quote the same words without having been refused.
fn refused_with(reply: &Value, phrase: &str) -> bool {
    reply["status"] != "success" && reply.to_string().contains(phrase)
}

/// Remember that run `run_id`, which an outside agent started, filed the request in `reply`, so
/// that its outcome goes on for that agent and never as the person's own work.
pub(crate) async fn keep_origin(
    host: &dyn AdministrationHost,
    sid: &str,
    run_id: &str,
    reply: &Value,
) -> Result<()> {
    let Some(id) = reply["output"]["id"].as_str() else {
        return Ok(());
    };
    // The chat's id lets the record go with its chat.
    let origin = json!({"session_id":sid,"run_id":run_id});
    let key = crate::host_tool::origin_key(id);
    host.store().put(&key, &origin).await
}

/// One Administrator tool call in a run.
pub struct Call<'a> {
    pub sid: &'a str,
    pub run_id: &'a str,
    /// The current run, already checked against the session and agent.
    pub run: &'a Value,
    pub agent: &'a str,
    pub name: &'a str,
    pub args: &'a Value,
    /// The pending tool call's ID; retries of one call reuse it.
    pub pending_id: &'a str,
    pub policy_version: u64,
}

/// Run one Administrator tool call.
pub fn execute<'a>(
    host: &'a dyn AdministrationHost,
    call: Call<'a>,
    cancel: CancellationToken,
) -> impl std::future::Future<Output = Result<Value>> + Send + 'a {
    webagent_boundary::future(execute_body(host, call, cancel))
}
async fn execute_body(
    host: &dyn AdministrationHost,
    call: Call<'_>,
    cancel: CancellationToken,
) -> Result<Value> {
    let Call {
        sid,
        run_id,
        run,
        agent: _,
        name,
        args,
        pending_id,
        policy_version: _,
    } = call;
    match name {
        "host_admin" => {
            // Writes still wait for an administrator's decision in the helper.
            let reply = crate::host_tool::call(args, sid, host.actor()).await?;
            if run["outside"].is_object() && args["action"] == "request" {
                // The request is filed either way, so this may not turn its answer into an error.
                if let Err(error) = keep_origin(host, sid, run_id, &reply).await {
                    tracing::warn!(%error, "host request origin not kept");
                }
            }
            Ok(reply)
        }
        "file_list" | "file_read" | "file_search" | "file_edit" | "file_write" => {
            let lookup = name == "file_search" && args["find"] == true;
            if lookup && !(args["broker_id"].is_null() && args["task_id"].is_null()) {
                return Ok(json!({"status":"rejected","error_kind":"invalid_arguments",
                    "output":"Not run; nothing changed. find searches the published checkout; omit broker_id"}));
            }
            if let Some(draft) = arguments::broker_file(sid, pending_id, name, args)? {
                let mut reply = broker_call(host, sid, run_id, name, &draft, cancel).await?;
                // A refused claim stays queued; say how to be woken when it is granted.
                // A scratch file written as source finds no broker work: name the sandbox.
                // Only a refusal gets these hints: a successful read or write may contain
                // either phrase in its own text without being refused.
                if refused_with(&reply, "No current broker work") {
                    reply["next"] = json!(
                        "This path is app source, which needs broker work. For a scratch \
                        file of your own, call the tool again with root: sandbox."
                    );
                }
                if refused_with(&reply, "ownership_conflict") {
                    // Queued behind another task's claim, not timed out.
                    reply["error_kind"] = json!("claim_queued");
                    reply["next"] = json!(
                        "Your task is now queued for these files behind the \
                        blockers named here. Call build_release wait with your broker_id and end \
                        your turn; a background notice wakes you when the claim is granted."
                    );
                }
                Ok(reply)
            } else {
                // An argument mistake is refused before any effect, so it must not read as an
                // unknown write outcome.
                let live = match arguments::live_file(args) {
                    Ok(live) => live,
                    Err(error) => {
                        return Ok(json!({"status":"rejected","error_kind":"invalid_arguments",
                            "output":format!("Not run; nothing changed. {error}")}))
                    }
                };
                // The host sets the lookup budgets from the live settings, never the model.
                let ranking = lookup.then(Ranking::load);
                let mut live = live;
                if let Some(ranking) = &ranking {
                    live["find_limits"] = ranking.worker_limits();
                }
                let started = std::time::Instant::now();
                let trusted = host.checkout(sid, run, name, codebase_revision(run)).await;
                let reply = host.worker(name, &live, sid, trusted, cancel).await?;
                if let Some(ranking) = ranking {
                    return Ok(ranked_blocks(host, sid, &live, reply, &ranking, started).await);
                }
                if name == "file_read" && reply["status"] == "success" {
                    find_log::read(host, sid, &live).await;
                }
                Ok(reply)
            }
        }
        // The direct live-checkout writer never becomes a broker draft. The worker only
        // prepares the new bytes (it cannot write the checkout); the broker writes them as the
        // checkout owner, only over the bytes the worker read, and records this agent's user as
        // the author (stream D2, security spec BUILD-4/BUILD-5).
        "checkout_edit" => {
            let grant = host.checkout(sid, run, name, codebase_revision(run)).await;
            let prepared = host.worker(name, args, sid, grant, cancel.clone()).await?;
            if prepared["status"] != "prepared" {
                return Ok(prepared);
            }
            let fingerprint = host.fingerprint(sid, run_id, name).await?;
            let administrator = host.administrator(sid).await?;
            let identity = trusted(host.actor(), sid, &json!(fingerprint), administrator);
            let reply = host
                .broker(
                    "checkout_write",
                    &prepared["write"],
                    sid,
                    Some(identity),
                    cancel,
                )
                .await?;
            Ok(if reply["status"] == "success" {
                json!({"status":"success","output":prepared["output"],
                    "previous_sha256":prepared["previous_sha256"],
                    "sha256":reply["output"]["sha256"]})
            } else {
                json!({"status":"failed","error_kind":"broker_refused",
                    "output":format!("Not written: {}", reply["output"].as_str().unwrap_or("the broker refused the edit"))})
            })
        }
        "build_work" => {
            let mut request = args.clone();
            // A stray argument an edit or release action does not take is dropped with a
            // one-line warning instead of being refused by the broker.
            let warning = drop_unknown_fields(&mut request);
            if request["request_id"].is_null() {
                request["request_id"] = json!(arguments::retry_id(sid, pending_id));
            }
            let request_id = request["request_id"]
                .as_str()
                .unwrap_or_default()
                .to_owned();
            let request_id = request_id.as_str();
            let action = args["action"].as_str();
            let reply = match action {
                // A read of the job; the run then follows it like a finish (engine recovery).
                // A wait on a Broker ID follows the task's queued claim request instead.
                Some("wait") if args["job_id"].is_null() && args["broker_id"].is_string() => {
                    let task = args["broker_id"].as_str().unwrap_or_default();
                    let read = json!({"action":"reservations","task_id":task});
                    let reply = broker_call(host, sid, run_id, name, &read, cancel).await?;
                    Ok(claim_wait(task, reply))
                }
                Some("wait") => {
                    let job_id = job_argument(args)?;
                    let status = json!({"action":"status","job_id":job_id,"request_id":request_id});
                    broker_call(host, sid, run_id, name, &status, cancel).await
                }
                Some("cancel") => {
                    let job_id = job_argument(args)?;
                    stop_job(host, sid, run_id, job_id, request_id, cancel).await
                }
                // Notes go through the broker, which vouches for the task. When the broker cannot
                // be reached at all, they go straight to the board service as this user.
                Some("note" | "notes" | "note_remove") => {
                    match broker_call(host, sid, run_id, name, &request, cancel).await {
                        Err(error) => board_direct(host, args).await.or(Err(error)),
                        reply => reply,
                    }
                }
                // Release when passed (build-service README): a deployment request made early,
                // so it passes only where a finish would run without asking for approval; it
                // carries the same server-read intent a finish sends.
                Some("check") if then_release(name, args) => {
                    let allowed = host
                        .fingerprint(sid, run_id, "build_work_then_release")
                        .await
                        .is_ok();
                    if allowed {
                        let intent = host.session_intent(sid).await?;
                        if !intent.is_null() {
                            request["intent"] = intent;
                        }
                        broker_call(host, sid, run_id, name, &request, cancel).await
                    } else {
                        Ok(json!({"status":"error","error_kind":"then_release_refused",
                            "no_effect":true,"output":THEN_RELEASE_REFUSED}))
                    }
                }
                // The newest request in the user's own words becomes the task's purpose, which
                // other tasks' overlap briefs show (build-service README "Overlap brief and wake").
                // Advice only: a begin never fails because the chat could not be read.
                Some("begin") => {
                    let intent = host.session_intent(sid).await.unwrap_or(Value::Null);
                    if let Some(purpose) = begin_purpose(&intent) {
                        request["purpose"] = json!(purpose);
                    }
                    broker_call(host, sid, run_id, name, &request, cancel).await
                }
                // The audit freezes the user's own words, read server side before admission.
                Some("finish") => {
                    let intent = host.session_intent(sid).await?;
                    if !intent.is_null() {
                        request["intent"] = intent;
                    }
                    broker_call(host, sid, run_id, name, &request, cancel).await
                }
                _ => broker_call(host, sid, run_id, name, &request, cancel).await,
            };
            let mut reply = reply?;
            // Status reads return a bounded, summary-first view (one read once returned 270 KB).
            if matches!(
                action,
                Some(
                    "status"
                        | "notes"
                        | "reservations"
                        | "preflight"
                        | "production_list"
                        | "maintenance"
                        | "takeover_preview"
                )
            ) {
                reply = bound_status(reply);
            }
            if let Some(warning) = warning {
                reply["warning"] = json!(warning);
            }
            Ok(reply)
        }
        // Steward reads and records: the broker grants them only to an administrator.
        "broker_events" | "broker_incidents" | "steward_action" => {
            broker_call(host, sid, run_id, name, args, cancel).await
        }
        "performance_work" => performance(host, sid, run_id, args, cancel).await,
        "repository_access" => repository_access(host, sid, args, cancel).await,
        "git_tool" | "resolve_conflict" | "commit_and_push" => {
            git(host, sid, name, args, cancel).await
        }
        _ => host.worker(name, args, sid, None, cancel).await,
    }
}

/// The order of a `find` lookup's candidates, best first: the word score (scaled so the
/// worker's best is 1) and the matcher's score blended equally, or the word score alone
/// when the matcher gave no scores.
#[must_use]
pub fn find_order(candidates: &[Value], meaning: Option<&[f32]>, words_weight: f64) -> Vec<usize> {
    let best = candidates
        .first()
        .and_then(|c| c["score"].as_f64())
        .unwrap_or(1.0)
        .max(1e-9);
    let mut order: Vec<(f64, usize)> = candidates
        .iter()
        .enumerate()
        .map(|(at, c)| {
            let words = c["score"].as_f64().unwrap_or(0.0) / best;
            let score = meaning.map_or(words, |scores| {
                words_weight * words + (1.0 - words_weight) * f64::from(scores[at])
            });
            (score, at)
        })
        .collect();
    order.sort_by(|a, b| b.0.total_cmp(&a.0));
    order.into_iter().map(|(_, at)| at).collect()
}

/// The text the matcher scores for one candidate.
#[must_use]
pub fn find_text(candidate: &Value) -> Vec<String> {
    vec![candidate["text"]
        .as_str()
        .unwrap_or("")
        .chars()
        .take(1900)
        .collect()]
}

/// Finish a `file_search` `find`: the worker scored named blocks on the query's words; the
/// matcher reranks its best and the two scores are blended by the live `words_weight` ([`Ranking`]), so a plain-language
/// question lands on code even when its words differ from the identifiers. Without the
/// matcher the word ranking stands.
pub(crate) async fn ranked_blocks(
    host: &dyn AdministrationHost,
    sid: &str,
    args: &Value,
    reply: Value,
    ranking: &Ranking,
    started: std::time::Instant,
) -> Value {
    let Some(found) = reply["output"]
        .as_str()
        .and_then(|text| serde_json::from_str::<Value>(text).ok())
        .filter(|found| found["find"] == true)
    else {
        return reply;
    };
    let candidates = found["candidates"].as_array().cloned().unwrap_or_default();
    if candidates.is_empty() {
        return json!({"status":"success","truncated":found["limited"],"output":format!(
            "No block under this path shares a word with the query ({} blocks scanned). Try other words, a wider path, or a literal search without find.",
            found["blocks"])});
    }
    let texts = candidates.iter().map(find_text).collect();
    let meaning = host
        .rank(args["query"].as_str().unwrap_or(""), texts)
        .await
        .filter(|scores| scores.len() == candidates.len());
    let order: Vec<usize> = find_order(&candidates, meaning.as_deref(), ranking.words_weight)
        .into_iter()
        .take(ranking.shown_blocks)
        .collect();
    let lines: Vec<String> = order
        .iter()
        .map(|&at| {
            let c = &candidates[at];
            let gist = c["gist"].as_str().unwrap_or("");
            let mut line = format!(
                "{}:{}-{}  {}",
                c["path"].as_str().unwrap_or(""),
                c["start"],
                c["end"],
                c["name"].as_str().unwrap_or("")
            );
            if !gist.is_empty() {
                line.push_str("\n    ");
                line.push_str(gist);
            }
            line
        })
        .collect();
    let by = if meaning.is_some() {
        "words and meaning"
    } else {
        "words only; the matcher is unavailable"
    };
    find_log::record(
        host,
        sid,
        find_log::Lookup {
            query: args["query"].as_str().unwrap_or(""),
            path: args["path"].as_str().unwrap_or("."),
            ranked_by: if meaning.is_some() {
                "words_and_meaning"
            } else {
                "words"
            },
            settings: json!({"words_weight": ranking.words_weight,
                "shown_blocks": ranking.shown_blocks, "limits": args["find_limits"]}),
            blocks: found["blocks"].as_u64().unwrap_or(0),
            candidates: candidates.len(),
            limited: found["limited"] == true,
            elapsed_ms: u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX),
            shown: find_log::shown(&candidates, &order),
        },
        ranking.log_days,
    )
    .await;
    json!({"status":"success","truncated":found["limited"],"output":format!(
        "{}\n({} of {} blocks shown, ranked by {by}; read the best one or two with file_read offset and limit before searching again)",
        lines.join("\n"), lines.len(), found["blocks"])})
}

/// Live-checkout reads see the codebase revision the run was admitted with.
fn codebase_revision(run: &Value) -> Option<Value> {
    run["asset_revision"]
        .as_str()
        .map(|revision| json!({"codebase_revision":revision}))
}

fn renewal_key(sid: &str) -> String {
    format!("administrator_host:{sid}")
}

/// Pin a renewal record so the watcher keeps the job's lease while its authority holds.
async fn register_renewal(
    host: &dyn AdministrationHost,
    sid: &str,
    run_id: &str,
    authority: &str,
    fingerprint: &str,
) -> Result<()> {
    // registered_at makes each build call a changed record, which the watcher renews at once.
    let record = json!({"session_id":sid,"run_id":run_id,"tool_name":authority,
        "access_fingerprint":fingerprint,"registered_at":webagent_host_core::now()});
    host.store().put(&renewal_key(sid), &record).await
}

/// Why a check with `then_release` was refused (the authority refusal itself is content-free).
const THEN_RELEASE_REFUSED: &str = "then_release refused: the broker may release on a pass only \
    where a finish would run without asking for approval (Auto mode, deployment allowed). Send \
    the check without then_release, then finish when it passes.";

/// Why a build call waits for the revoke of this chat's earlier jobs.
const REVOKE_OWED: &str = "Not sent: this chat's build permission was withdrawn earlier and the \
    build service has not confirmed yet that the jobs it covered are stopped. Try again in a minute.";

/// A broker request admitted under the call's current authority.
async fn broker_call(
    host: &dyn AdministrationHost,
    sid: &str,
    run_id: &str,
    name: &str,
    args: &Value,
    cancel: CancellationToken,
) -> Result<Value> {
    let action = args["action"].as_str();
    let authority = authority_for(name, args);
    let fingerprint = host.admit(sid, run_id, authority, args).await?;
    if renews(name, action) {
        if !crate::watch::settled(host, sid).await? {
            return Ok(
                json!({"status":"error","error_kind":"not_started","no_effect":true,
                "output":REVOKE_OWED}),
            );
        }
        register_renewal(host, sid, run_id, authority, &fingerprint).await?;
    }
    let mut forwarded = args.clone();
    if let Some(object) = forwarded.as_object_mut() {
        object.retain(|_, value| !value.is_null());
    }
    let administrator = host.administrator(sid).await?;
    let mut identity = trusted(host.actor(), sid, &json!(fingerprint), administrator);
    // New work records the chat's title as its owning session on the Builds page.
    if action == Some("begin") {
        if let Some(title) = host
            .session_title(sid)
            .await?
            .filter(|t| !t.trim().is_empty())
        {
            identity["session_name"] = json!(title);
        }
    }
    host.broker(name, &forwarded, sid, Some(identity), cancel)
        .await
}

/// What a `wait` on a Broker ID returns: `waiting_claims` while the task has a queued
/// claim request, so the run follows it like a job; otherwise the task's state.
fn claim_wait(task: &str, reply: Value) -> Value {
    if reply["status"] != "success" {
        return reply;
    }
    let row = reply["output"]["tasks"].as_array().and_then(|rows| {
        rows.iter()
            .find(|row| row["label"] == task && row["owned_by_caller"] == true)
    });
    match row {
        Some(row) if row["requested"].as_array().is_some_and(|q| !q.is_empty()) => {
            json!({"status":"success","output":{"status":"waiting_claims","broker_id":task,
                "requested":row["requested"]}})
        }
        Some(row) => json!({"status":"success","output":{"status":row["state"],"broker_id":task,
            "scopes":row["scopes"],"message":"No queued claim request: nothing to wait for."}}),
        None => json!({"status":"error","error_kind":"invalid_arguments",
            "output":format!("No open task of this session is named {task}")}),
    }
}

/// The `job_id` a `wait` or `cancel` names: a broker Job ID, never a task ID.
fn job_argument(args: &Value) -> Result<&str> {
    args["job_id"]
        .as_str()
        .filter(|id| id.len() == 36 && id.chars().all(|c| c.is_ascii_hexdigit() || c == '-'))
        .ok_or_else(|| anyhow!("wait and cancel need the Broker Job ID as job_id"))
}

/// Stop one broker job this session owns, under `build_work` authority in run `run_id`.
/// The task stays, so it can be reopened and fixed; a job that already started deploying
/// is recorded by the broker as uncertain rather than stopped.
pub async fn stop_job(
    host: &dyn AdministrationHost,
    sid: &str,
    run_id: &str,
    job_id: &str,
    request_id: &str,
    cancel: CancellationToken,
) -> Result<Value> {
    let args = json!({"action":"cancel","job_id":job_id});
    let fingerprint = host.admit(sid, run_id, "build_work", &args).await?;
    let administrator = host.administrator(sid).await?;
    let identity = trusted(host.actor(), sid, &json!(fingerprint), administrator);
    // Unbatched jobs stop alone; the broker refuses if the job joined a batch meanwhile.
    let request = json!({"job_id":job_id,"request_id":request_id,"expected_job_ids":[job_id]});
    host.broker("v3_build_cancel", &request, sid, Some(identity), cancel)
        .await
}

/// Job states after which a task's job no longer runs.
const STOPPED: &[&str] = &[
    "completed",
    "failed",
    "stale",
    "cancelled",
    "uncertain",
    "interrupted",
];

/// Cancel a whole broker task from the chat: stop its running or queued job, then abandon
/// the task, discarding its unreleased edits and freeing its reservations. A job that
/// takes longer than about 40 s to stop is left `stopping` (repeat the request once it
/// has stopped); an uncertain job is never abandoned, since its effects need reconciling.
pub async fn cancel_task(
    host: &dyn AdministrationHost,
    sid: &str,
    run_id: &str,
    task_id: &str,
    job_id: Option<&str>,
    request_id: &str,
) -> Result<Value> {
    if let Some(job_id) = job_id {
        let read = |job_id: &str| {
            let status = json!({"action":"status","job_id":job_id,"request_id":request_id});
            async move {
                let reply = broker_call(
                    host,
                    sid,
                    run_id,
                    "build_work",
                    &status,
                    CancellationToken::new(),
                )
                .await?;
                Ok::<_, anyhow::Error>(reply["output"]["status"].as_str().map(str::to_owned))
            }
        };
        let mut state = read(job_id).await?;
        if !state.as_deref().is_some_and(|s| STOPPED.contains(&s)) {
            let stop_id = format!("{request_id}-stop");
            let reply = stop_job(
                host,
                sid,
                run_id,
                job_id,
                &stop_id,
                CancellationToken::new(),
            )
            .await?;
            if reply["status"] != "success" {
                return Ok(reply);
            }
            for _ in 0..20 {
                state = read(job_id).await?;
                if state.as_deref().is_some_and(|s| STOPPED.contains(&s)) {
                    break;
                }
                tokio::time::sleep(Duration::from_secs(2)).await;
            }
        }
        match state.as_deref() {
            Some("uncertain") => {
                return Ok(json!({"status":"success","output":{"state":"uncertain",
                    "job_id":job_id,"reason":"The job had started deploying; reconcile it before abandoning"}}));
            }
            Some(s) if STOPPED.contains(&s) => {}
            _ => {
                return Ok(json!({"status":"success","output":{"state":"stopping",
                    "job_id":job_id,"reason":"Stop requested; cancel the task again once it has stopped"}}));
            }
        }
    }
    let abandon = json!({"action":"abandon","task_id":task_id,"request_id":request_id});
    let reply = broker_call(
        host,
        sid,
        run_id,
        "build_work",
        &abandon,
        CancellationToken::new(),
    )
    .await?;
    if reply["status"] != "success" {
        return Ok(reply);
    }
    Ok(json!({"status":"success","output":{"state":"abandoned","task_id":task_id}}))
}

async fn git(
    host: &dyn AdministrationHost,
    sid: &str,
    name: &str,
    args: &Value,
    cancel: CancellationToken,
) -> Result<Value> {
    let transport = host.repository(sid).await?;
    if !arguments::live_git_operation(name, args)? {
        return host.worker(name, args, sid, Some(transport), cancel).await;
    }
    if !host.administrator(sid).await? {
        bail!("Live checkout Git requires current administrator authority");
    }
    let mut request = args.clone();
    request["action"] = json!("git_tool");
    let repository = Some(json!({"repository":transport}));
    host.worker("administrator_file_git", &request, sid, repository, cancel)
        .await
}

/// Cancel or reconcile an existing performance request by its original identity. It uses
/// the admitted fingerprint rather than granting fresh authority after the caller has
/// cancelled or lost access.
async fn performance_cancel_existing(
    host: &dyn AdministrationHost,
    sid: &str,
    forwarded: &Value,
    fingerprint: &str,
    last: Value,
) -> Value {
    let identity = || trusted(host.actor(), sid, &json!(fingerprint), false);
    let mut args = forwarded.clone();
    args["action"] = json!("cancel");
    let cancel = host.broker(
        "performance_work",
        &args,
        sid,
        Some(identity()),
        CancellationToken::new(),
    );
    let _ = tokio::time::timeout(Duration::from_secs(3), cancel).await;
    args["action"] = json!("status");
    for _ in 0..3 {
        let status = host.broker(
            "performance_work",
            &args,
            sid,
            Some(identity()),
            CancellationToken::new(),
        );
        if let Ok(Ok(receipt)) = tokio::time::timeout(Duration::from_secs(2), status).await {
            if receipt["status"] == "success" && !arguments::performance_pending(&receipt) {
                return receipt;
            }
        }
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
    json!({"status":"uncertain","uncertain":true,
        "output":{"receipt":last,"cancel_requested":true,
            "reason":"Performance interruption requires inspection of the existing request; never re-admit it."}})
}

/// A performance experiment request. Effect actions wait in the foreground while the
/// caller's authority holds, and are cancelled by their original identity otherwise.
async fn performance(
    host: &dyn AdministrationHost,
    sid: &str,
    run_id: &str,
    args: &Value,
    cancel: CancellationToken,
) -> Result<Value> {
    if args.get("settings").is_some() || args.get("plugin_generation").is_some() {
        bail!("Effective performance settings are runtime owned")
    }
    let run = host.run(run_id).await?;
    let requested = match run
        .get("optimization_request")
        .and_then(|v| v.get("settings"))
    {
        Some(settings) => Some(settings.clone()),
        None => host
            .access(sid, &[])
            .await?
            .ok_or_else(|| anyhow!("Session not found"))?
            .settings
            .get("optimization")
            .cloned(),
    };
    let mut forwarded = args.clone();
    forwarded["settings"] = host.optimization_settings(requested)?;
    let generation = host
        .optimization_generation()
        .ok_or_else(|| anyhow!("Optimization plugin unavailable"))?;
    forwarded["plugin_generation"] = json!(generation);
    let fingerprint = host.fingerprint(sid, run_id, "performance_work").await?;
    let wait = arguments::performance_effect_action(args);
    // Receipt reads and explicit cancellation cannot replace the renewal record
    // belonging to an independently executing performance job.
    if wait {
        register_renewal(host, sid, run_id, "performance_work", &fingerprint).await?;
    }
    let admitted = broker_call(
        host,
        sid,
        run_id,
        "performance_work",
        &forwarded,
        cancel.clone(),
    )
    .await;
    let mut receipt = match admitted {
        Ok(value) => value,
        Err(_) if wait => {
            // Submission may have reached the broker. Reconcile or cancel by the
            // original identity rather than repeat an admission with new IDs.
            tracing::warn!("Performance admission interrupted; existing receipt retained");
            let unknown = json!({"status":"unknown","reason":"Performance admission acknowledgement interrupted"});
            return Ok(
                performance_cancel_existing(host, sid, &forwarded, &fingerprint, unknown).await,
            );
        }
        Err(error) => return Err(error),
    };
    if !wait {
        return Ok(receipt);
    }
    let mut status_args = forwarded.clone();
    status_args["action"] = json!("status");
    while arguments::performance_pending(&receipt) {
        tokio::select! {
            () = cancel.cancelled() => {
                return Ok(performance_cancel_existing(host, sid, &forwarded, &fingerprint, receipt).await);
            }
            () = tokio::time::sleep(Duration::from_secs(1)) => {}
        }
        let fresh = host.fingerprint(sid, run_id, "performance_work").await;
        if !fresh.is_ok_and(|value| value == fingerprint) {
            return Ok(
                performance_cancel_existing(host, sid, &forwarded, &fingerprint, receipt).await,
            );
        }
        // Status uses the same request, pinned inputs and runtime settings. The broker
        // never schedules effects for a status request.
        let status = broker_call(
            host,
            sid,
            run_id,
            "performance_work",
            &status_args,
            cancel.clone(),
        );
        match tokio::time::timeout(Duration::from_secs(5), status).await {
            Ok(Ok(value)) if value["status"] == "success" => receipt = value,
            _ => {
                return Ok(performance_cancel_existing(
                    host,
                    sid,
                    &forwarded,
                    &fingerprint,
                    receipt,
                )
                .await)
            }
        }
    }
    Ok(receipt)
}

/// Read up to 64 KiB of a response body, or nothing if it is larger or fails.
async fn bounded_body(
    mut response: reqwest::Response,
    cancel: &CancellationToken,
) -> Result<Vec<u8>> {
    let mut bytes = Vec::new();
    loop {
        let chunk = tokio::select! {
            () = cancel.cancelled() => bail!("Repository metadata cancelled"),
            chunk = response.chunk() => chunk,
        };
        match chunk {
            Ok(Some(chunk)) if bytes.len() + chunk.len() <= 65536 => {
                bytes.extend_from_slice(&chunk)
            }
            Ok(None) => return Ok(bytes),
            _ => return Ok(Vec::new()),
        }
    }
}

/// GitHub's reported roles for one repository connection. Roles never establish token
/// write scope or branch protection permission.
async fn repository_metadata(
    client: &reqwest::Client,
    connection: &Value,
    url: &reqwest::Url,
    cancel: &CancellationToken,
) -> Result<Value> {
    let mut metadata = json!({"verified":false,"reason":"provider_metadata_unavailable",
        "reported_roles":Value::Null,"push_permission":"unverified"});
    let parts: Vec<&str> = url.path().trim_matches('/').split('/').collect();
    let [owner, name] = parts.as_slice() else {
        return Ok(metadata);
    };
    let plain = |part: &str| {
        !part.is_empty()
            && part
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"_.-".contains(&b))
    };
    if url.host_str() != Some("github.com") || !plain(owner) || !plain(name) {
        return Ok(metadata);
    }
    let repo = name.strip_suffix(".git").unwrap_or(name);
    let mut request = client
        .get(format!("https://api.github.com/repos/{owner}/{repo}"))
        .header("user-agent", webagent_configuration::brand::user_agent())
        .header("accept", "application/vnd.github+json");
    if let Some(token) = connection["token"].as_str() {
        request = request.bearer_auth(token);
    }
    let response = tokio::select! {
        () = cancel.cancelled() => bail!("Repository metadata cancelled"),
        response = request.send() => response,
    };
    let Ok(response) = response else {
        return Ok(metadata);
    };
    let status = response.status().as_u16();
    if response
        .content_length()
        .is_some_and(|length| length > 65536)
    {
        metadata["reason"] = json!("metadata_too_large");
        return Ok(metadata);
    }
    let bytes = bounded_body(response, cancel).await?;
    if status != 200 {
        metadata["http_status"] = json!(status);
        metadata["reason"] = json!("metadata_read_unverified");
        return Ok(metadata);
    }
    if let Ok(value) = serde_json::from_slice::<Value>(&bytes) {
        let permissions = &value["permissions"];
        let roles = json!({"pull":permissions["pull"].as_bool(),
            "push":permissions["push"].as_bool(),"admin":permissions["admin"].as_bool()});
        metadata = json!({"verified":true,"http_status":status,"reported_roles":roles,
            "push_permission":"unverified",
            "note":"Repository roles do not establish token write scope or branch protection permission"});
    }
    Ok(metadata)
}

/// The caller's repository connections, optionally checked against the provider. Never
/// mutates anything or returns credentials, and fails if grants change during the read.
async fn repository_access(
    host: &dyn AdministrationHost,
    sid: &str,
    args: &Value,
    cancel: CancellationToken,
) -> Result<Value> {
    let verify = arguments::repository_access(args)?;
    let transport = host.repository(sid).await?;
    let fingerprint = digest(&transport);
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(10))
        .redirect(reqwest::redirect::Policy::none())
        .build()?;
    let connections = transport["connections"]
        .as_array()
        .ok_or_else(|| anyhow!("Repository configuration invalid"))?;
    let mut rows = Vec::with_capacity(connections.len());
    for connection in connections {
        let raw = connection["url"].as_str().unwrap_or("");
        let url = reqwest::Url::parse(raw)?;
        let metadata = if verify {
            repository_metadata(&client, connection, &url, &cancel).await?
        } else {
            json!({"verified":false,"reason":"not_requested","reported_roles":Value::Null,
                "push_permission":"unverified"})
        };
        rows.push(json!({"connection_id":connection["id"],"url":raw,
            "credential_present":connection["token"].is_string(),
            "revision":connection["revision"],"metadata":metadata}));
    }
    if digest(&host.repository(sid).await?) != fingerprint {
        bail!("Repository grants or credential references changed during read");
    }
    Ok(
        json!({"status":"success","output":{"agent_id":transport["agent_id"],
        "revision":transport["revision"],"connections":rows,"mutations_performed":false,
        "credentials_exposed":false}}),
    )
}

/// One note action sent straight to the board service (the broker is unreachable). The board knows
/// the app by its Linux user and records the signed-in user as the author, with the task unverified.
async fn board_direct(host: &dyn AdministrationHost, args: &Value) -> Result<Value> {
    let request = webagent_administration::board::request(args, host.actor())
        .ok_or_else(|| anyhow::anyhow!("Not a board action"))?;
    let reply = board_call(&request).await?;
    Ok(if reply["status"] == "success" {
        json!({"status":"success","output":{"via":"board service (broker unreachable; task unverified)","result":reply["output"]}})
    } else {
        json!({"status":"error","output":reply["error"]})
    })
}

/// One request to the board service over its socket, with its raw reply.
pub(crate) async fn board_call(request: &Value) -> Result<Value> {
    use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
    let exchange = async {
        let mut stream =
            tokio::net::UnixStream::connect(webagent_administration::board::socket()).await?;
        stream
            .write_all((request.to_string() + "\n").as_bytes())
            .await?;
        let mut line = String::new();
        BufReader::new(stream)
            .take(64 * 1024)
            .read_line(&mut line)
            .await?;
        anyhow::Ok(serde_json::from_str::<Value>(&line)?)
    };
    tokio::time::timeout(Duration::from_secs(5), exchange).await?
}

/// The broker's `begin` purpose: the newest user message of an [`intent_record`], trimmed
/// and cut to the broker's 4000-character limit; `None` when the chat has none.
pub fn begin_purpose(intent: &Value) -> Option<String> {
    let text = intent["raw_messages"].as_array()?.last()?["text"]
        .as_str()?
        .trim();
    (!text.is_empty()).then(|| text.chars().take(4000).collect())
}

/// The raw user messages and task list the build broker freezes as an audit's intent.
/// `labels` maps a chat message id to its task-list request label (`u7`), which a finish
/// cites to name the requests it delivers.
pub fn intent_record(
    rows: &[Value],
    task_list: Option<Value>,
    labels: &std::collections::HashMap<String, String>,
) -> Value {
    let raw_messages: Vec<Value> = rows
        .iter()
        .filter(|row| row["role"] == "user")
        // Other agents' messages, background notices and text after a Stop are stored as role user with a message_kind; only the user's own words count.
        .filter(|row| {
            row["message_kind"]
                .as_str()
                .is_none_or(|kind| kind == "user")
        })
        .filter_map(|row| {
            let text = match &row["content"] {
                Value::String(text) => text.clone(),
                Value::Object(map) => map
                    .get("text")
                    .or_else(|| map.get("content"))
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_owned(),
                _ => String::new(),
            };
            // A literal, like the page-event line: this crate does not depend on webagent_chat
            // (`AUDITOR_NOTE` there).
            (!text.trim().is_empty()
                && !text.starts_with("[Page event] ")
                && !text.starts_with("[From the build auditor, not the user."))
            .then(|| {
                let mut message = json!({"role": "user", "text": text});
                // The send time lets the broker drop requests from the session's earlier task.
                if row["created_at"].is_number() {
                    message["at"] = row["created_at"].clone();
                }
                let id = row["id"].as_str().unwrap_or_default();
                if let Some(label) = labels.get(id) {
                    message["id"] = json!(id);
                    message["label"] = json!(label);
                }
                message
            })
        })
        .collect();
    let list = task_list
        .and_then(|document| document["list"].as_object().cloned().map(Value::Object))
        .unwrap_or_else(|| json!({}));
    json!({"raw_messages": raw_messages, "task_list": list})
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn broker_hints_require_a_refusal_whose_text_carries_the_phrase() {
        let success = json!({"status":"success","output":{"text":"No current broker work"}});
        assert!(!refused_with(&success, "No current broker work"));
        let refused =
            json!({"status":"failed","output":"No current broker work; start with begin"});
        assert!(refused_with(&refused, "No current broker work"));
        let conflict = json!({"status":"failed","output":{"kind":"ownership_conflict"}});
        assert!(refused_with(&conflict, "ownership_conflict"));
    }

    use std::collections::HashMap;

    #[test]
    fn begin_purpose_is_the_newest_request_bounded() {
        let intent = json!({"raw_messages": [{"text": "first"}, {"text": "  fix the menu  "}]});
        assert_eq!(begin_purpose(&intent).as_deref(), Some("fix the menu"));
        let long = json!({"raw_messages": [{"text": "\u{e9}".repeat(5000)}]});
        assert_eq!(
            begin_purpose(&long).map(|text| text.chars().count()),
            Some(4000)
        );
        assert_eq!(begin_purpose(&json!({"raw_messages": []})), None);
        assert_eq!(
            begin_purpose(&json!({"raw_messages": [{"text": "   "}]})),
            None
        );
        assert_eq!(begin_purpose(&Value::Null), None);
    }

    #[test]
    fn intent_record_keeps_only_the_users_words_and_the_task_list() {
        let rows = vec![
            json!({"role":"user","content":"Fix the docs"}),
            json!({"role":"assistant","content":"Working on it"}),
            json!({"role":"user","content":{"text":"Also update the index"}}),
            json!({"role":"user","content":"   "}),
        ];
        let record = intent_record(
            &rows,
            Some(json!({"session_id":"s","list":{"sections":[{"id":"s1","title":"Fix docs"}]}})),
            &HashMap::new(),
        );
        assert_eq!(
            record["raw_messages"],
            json!([
                {"role":"user","text":"Fix the docs"},
                {"role":"user","text":"Also update the index"}
            ])
        );
        assert_eq!(record["task_list"]["sections"][0]["id"], "s1");
        assert_eq!(
            intent_record(&rows, None, &HashMap::new())["task_list"],
            json!({})
        );
    }

    #[test]
    fn intent_record_leaves_out_agent_notice_and_page_event_messages() {
        let rows = vec![
            json!({"role":"user","content":"Fix the docs"}),
            json!({"role":"user","message_kind":"agent_message","content":"Broker check ended"}),
            json!({"role":"user","message_kind":"after_stop","content":"late text"}),
            json!({"role":"user","content":"[Page event] clicked buy"}),
        ];
        assert_eq!(
            intent_record(&rows, None, &HashMap::new())["raw_messages"],
            json!([{"role":"user","text":"Fix the docs"}])
        );
    }

    #[test]
    fn intent_record_leaves_out_the_build_audits_own_messages() {
        let rows = vec![
            json!({"role":"user","content":"[From the build auditor, not the user. Build audit aud-1: fix it]"}),
            json!({"role":"user","content":"please [From the build auditor, not the user. keep this"}),
        ];
        assert_eq!(
            intent_record(&rows, None, &HashMap::new())["raw_messages"],
            json!([{"role":"user","text":"please [From the build auditor, not the user. keep this"}])
        );
    }

    #[test]
    fn intent_record_sends_each_messages_send_time() {
        let rows = vec![
            json!({"role":"user","content":"Revoke builds","created_at":1_699_999_000}),
            json!({"role":"user","content":"Update the docs","created_at":1_700_000_100}),
        ];
        assert_eq!(
            intent_record(&rows, None, &HashMap::new())["raw_messages"],
            json!([
                {"role":"user","text":"Revoke builds","at":1_699_999_000},
                {"role":"user","text":"Update the docs","at":1_700_000_100}
            ])
        );
    }

    #[test]
    fn intent_record_names_each_counted_request_by_its_label_and_message_id() {
        let rows = vec![
            json!({"id":"user:r1","role":"user","content":"Revoke builds"}),
            json!({"id":"user:r2","role":"user","content":"Update the docs"}),
        ];
        let labels = HashMap::from([("user:r2".to_owned(), "u2".to_owned())]);
        assert_eq!(
            intent_record(&rows, None, &labels)["raw_messages"],
            json!([
                {"role":"user","text":"Revoke builds"},
                {"role":"user","text":"Update the docs","id":"user:r2","label":"u2"}
            ])
        );
    }
}
