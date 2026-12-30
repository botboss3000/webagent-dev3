//! The start of a direct call: found again when it is a repeat, checked, counted, and stored as
//! a run that the loop picks up.
use crate::burst::{most_calls, Burst};
use crate::repeat::{self, Decision, Earlier, End};
use crate::wait::{self, State};
use crate::{seconds, ToolPort};
use anyhow::anyhow;
use axum::http::StatusCode;
use serde_json::{json, Value};
use std::time::Duration;
use tokio::time::Instant;
use webagent_access::authority::LiveAccess;
use webagent_access::outside_access::Settings;
use webagent_access_host_storage::{AccessPolicyStore, AccessRepositoryStore};
use webagent_app_access::message_counts::{enforce_turn_limits, record_turn, turn_record};
use webagent_app_state::App;
use webagent_engine::output::canonical_build_calls;
use webagent_engine::tools::retry_guard::{self, REPEAT_ARG};
use webagent_engine::{usage_ledger, wake, workflow};
use webagent_files_host_storage::StorageLimitsStoreExt;
use webagent_host_core::{digest, key, now, uuid, ApiError};
use webagent_native_catalog::runtime_config::Config;
use webagent_outside_agents::{child_of, Connection, Way};
use webagent_outside_agents_host::held;
use webagent_outside_agents_host_storage::{allowed, move_label};
use webagent_storage_host::requester_quota::limit_refusal;
use webagent_store_host::participation::ParticipationStoreExt;
use webagent_store_host::store::StoreExt;
use webagent_store_host::Store;

/// Longest arguments of one call, in bytes.
const ARGUMENT_BYTES: usize = 65_536;
/// How long a call waits for a place among the runs its account or agent may have at once.
const PLACE_WAIT: Duration = Duration::from_secs(20);
/// What a caller without a place is told to wait.
const BUSY_SECONDS: u64 = 60;
/// How long a call is remembered, so that its repeat finds it.
const KEPT_SECONDS: i64 = 48 * 60 * 60;

/// What became of the wish to call a tool.
#[derive(Debug)]
pub enum Started {
    Call(Call),
    NotStarted(NotStarted),
}

/// A direct call that is stored.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Call {
    pub run_id: String,
    /// It is the earlier call with the same arguments; nothing new was started.
    pub repeated: bool,
    /// What the outside agent has to know about that, with the result.
    pub notice: Option<String>,
}

/// Why nothing was started. The text is for the outside agent.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct NotStarted {
    pub reason: Reason,
    pub text: String,
    /// When asking again makes sense, in seconds.
    pub retry_after: Option<u64>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Reason {
    /// The arguments are no object, too long, or name something only this app sets.
    InvalidArguments,
    /// The administrator stopped all work in the app.
    AppStopped,
    /// The person's storage is full.
    StorageFull,
    /// The connection, a switch, the person's level or the chat does not allow it now.
    AccessEnded,
    /// Off for this person, left out for outside agents, or never there: all say the same.
    UnknownTool,
    /// Too many calls are unfinished.
    TooManyOpen,
    /// The person's messages or model budget are used up.
    AllowanceUsed,
    /// The person stopped this outside agent and has not let it go on.
    StoppedByPerson,
    /// No place among the runs at once.
    Busy,
}

impl Reason {
    /// The name in the interface for outside agents.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::InvalidArguments => "invalid_arguments",
            Self::AppStopped => "app_stopped",
            Self::StorageFull => "storage_full",
            Self::AccessEnded => "access_ended",
            Self::UnknownTool => "unknown_tool",
            Self::TooManyOpen => "too_many_open",
            Self::AllowanceUsed => "allowance_used",
            Self::StoppedByPerson => "stopped_by_person",
            Self::Busy => "busy",
        }
    }
}

/// One wish to call a tool.
struct Wish<'a> {
    from: &'a Connection,
    chat: &'a str,
    /// The name the caller used, which has to be on its list.
    asked: &'a str,
    /// The tool that runs, as for the app's own model: the build tools are faces of one.
    tool: &'a str,
    args: &'a Value,
}

enum Attempt {
    Settled(Started),
    /// Stored as a new call; a new burst, which counts as a message, has the call's id.
    New {
        run_id: String,
        new_burst: bool,
    },
    /// Every run place is taken.
    Full,
    /// The call may start, but nobody has reviewed what it saves.
    Unreviewed,
}

fn refuse(reason: Reason, text: impl Into<String>) -> Attempt {
    Attempt::Settled(Started::NotStarted(NotStarted {
        reason,
        text: text.into(),
        retry_after: None,
    }))
}

/// Start `tool` with `args` for `from` in its own chat `chat`, or find the same call again. The
/// store of `app` is that of `from`'s person. Whoever sends the request has checked the
/// connection and counted the call against its speed. With every run place taken it waits for one
/// at most `most`, and never longer than [`PLACE_WAIT`].
pub async fn start_call<P: ToolPort>(
    app: &App,
    tools: &P,
    from: &Connection,
    chat: &str,
    tool: &str,
    args: &Value,
    most: Duration,
) -> Result<Started, ApiError> {
    if app.store.current_user_id() != from.user_id || from.way != Way::McpTools {
        return Err(anyhow!("A direct call for another account or way").into());
    }
    let runs = runs_as(tool, args);
    let wish = Wish {
        from,
        chat,
        asked: tool,
        tool: &runs,
        args,
    };
    let place = PLACE_WAIT.min(most);
    let mut deadline = Instant::now() + place;
    let mut reviewed = false;
    loop {
        match attempt(app, tools, &wish, reviewed).await? {
            // Once for a call, however long it waits for a place.
            Attempt::Unreviewed => {
                tools.review(app, from, args).await?;
                reviewed = true;
                deadline = Instant::now() + place;
            }
            Attempt::Settled(started) => return Ok(started),
            Attempt::New { run_id, new_burst } => {
                wake::notify_account(&app.control_dir, &from.user_id, wake::Kind::Run).await;
                if new_burst {
                    // The count was stored with the call; this only drops old ones.
                    if let Err(error) = record_turn(app, &from.agent_id, &run_id).await {
                        tracing::warn!(%error, "Old message counts not dropped");
                    }
                }
                return Ok(Started::Call(Call {
                    run_id,
                    repeated: false,
                    notice: None,
                }));
            }
            Attempt::Full if Instant::now() < deadline => {
                tokio::time::sleep(Duration::from_secs(1)).await;
            }
            Attempt::Full => {
                return Ok(Started::NotStarted(NotStarted {
                    reason: Reason::Busy,
                    text: "Everything this account or agent may run at once is in use. Send the \
                           call again in a minute."
                        .into(),
                    retry_after: Some(BUSY_SECONDS),
                }))
            }
        }
    }
}

/// Everything from the repeat to the stored run, one call of an account at a time.
async fn attempt<P: ToolPort>(
    app: &App,
    tools: &P,
    wish: &Wish<'_>,
    reviewed: bool,
) -> Result<Attempt, ApiError> {
    let (from, store) = (wish.from, &app.store);
    if let Some(text) = unusable(wish.args) {
        return Ok(refuse(Reason::InvalidArguments, text));
    }
    let _gate = app.gate.shared().await;
    let _account = app.gate.accounts(&from.user_id, &from.user_id).await;
    let time = seconds();
    let settings = Settings::live(&store.read_access_policy()?);
    let call_key = repeat::call_key(&from.id, wish.chat, wish.asked, wish.args);
    let burst = Burst::newest(&store.pool, &from.id).await?;
    let repeated = match again(app, wish, &call_key, burst.as_ref(), time, &settings).await? {
        Again::Settled(call) => return Ok(Attempt::Settled(Started::Call(call))),
        Again::New(guard) => guard,
    };
    if app.shutoff().await? {
        return Ok(refuse(
            Reason::AppStopped,
            "All work in this app is stopped at the moment.",
        ));
    }
    if store.storage_full().await? {
        return Ok(refuse(
            Reason::StorageFull,
            "The person's storage is full. Nothing runs until they free some.",
        ));
    }
    let mut run = new_run(app, wish, repeated);
    let Some(access) = admitted(app, wish, &mut run, time).await? else {
        return Ok(refuse(Reason::AccessEnded, "This is not allowed now."));
    };
    workflow::record(
        &mut run,
        &Config::read(&app.runtime_path)?.policy()?,
        &workflow::Input::Admission {
            request_digest: digest(wish.args),
        },
        workflow::Decision::Pass,
    )?;
    let offered = tools.offered(app, from, Some(wish.chat)).await?;
    let Some(offer) = offered.iter().find(|offer| offer["name"] == wish.asked) else {
        // The same words for every reason: a refusal never says which tools exist.
        return Ok(refuse(
            Reason::UnknownTool,
            "There is no such tool. Ask for the list of tools again.",
        ));
    };
    // What a tool saves is read again in the person's other chats.
    if !reviewed && offer["effect"] != "read" {
        return Ok(Attempt::Unreviewed);
    }
    if let Some(text) = too_many_open(app, wish, &settings).await? {
        return Ok(refuse(Reason::TooManyOpen, text));
    }
    let burst_id = burst
        .filter(|burst| burst.goes_on(time, &settings, most_calls(&access, &settings)))
        .map(|burst| burst.id);
    let new_burst = burst_id.is_none();
    if let Some(text) = allowance_used(app, from, &access, new_burst).await? {
        return Ok(refuse(Reason::AllowanceUsed, text));
    }
    let stopped = || {
        refuse(
            Reason::StoppedByPerson,
            "The person stopped you in the app. Nothing runs until they let you continue there.",
        )
    };
    // Asked again in the transaction; here it saves a run place that nothing would use.
    let mut connection = store.pool.acquire().await.map_err(anyhow::Error::from)?;
    if held(store, &mut connection, from).await?.is_some() {
        return Ok(stopped());
    }
    drop(connection);
    if let Err(error) = store.reserve_requester_run(&run).await {
        if limit_refusal(&error) {
            return Ok(Attempt::Full);
        }
        return Err(error.into());
    }
    let run_id = run["id"].as_str().unwrap_or_default().to_owned();
    let row = Row {
        run_id: &run_id,
        call_key: &call_key,
        burst_id: burst_id.as_deref().unwrap_or(&run_id),
        created_at: time,
    };
    if !store_call(store, wish, &row, &mut run, new_burst).await? {
        return Ok(stopped());
    }
    Ok(Attempt::New { run_id, new_burst })
}

/// The name under which the loop runs `tool` with `args`.
fn runs_as(tool: &str, args: &Value) -> String {
    let mut call = [json!({"type":"function_call","name":tool,"arguments":args})];
    canonical_build_calls(&mut call);
    call[0]["name"].as_str().unwrap_or(tool).to_owned()
}

/// Why `args` cannot be the arguments of a call. The tool's own check comes in the run.
fn unusable(args: &Value) -> Option<&'static str> {
    if !args.is_object() {
        return Some("The arguments must be an object.");
    }
    if !args["_execution_mode"].is_null() {
        return Some("Direct calls have no _execution_mode. Leave it out.");
    }
    (args.to_string().len() > ARGUMENT_BYTES).then_some("The arguments are too long.")
}

/// What an earlier call with the same arguments means for this one.
enum Again {
    Settled(Call),
    /// A run of its own, and what its repeat guard has to know.
    New(Option<Value>),
}

async fn again(
    app: &App,
    wish: &Wish<'_>,
    call_key: &str,
    burst: Option<&Burst>,
    time: i64,
    settings: &Settings,
) -> anyhow::Result<Again> {
    let row: Option<(String, String, Option<i64>)> = sqlx::query_as(
        "SELECT run_id,burst_id,handed_over_at FROM outside_calls \
         WHERE connection_id=? AND call_key=? ORDER BY created_at DESC,rowid DESC LIMIT 1",
    )
    .bind(&wish.from.id)
    .bind(call_key)
    .fetch_optional(&app.store.pool)
    .await?;
    let Some((run_id, burst_id, handed_over_at)) = row else {
        return Ok(Again::New(None));
    };
    // A row without its run says nothing.
    let Some(seen) = wait::look(&app.store, &run_id).await? else {
        return Ok(Again::New(None));
    };
    let end = match seen.state {
        State::Running | State::WaitingForPerson => End::Open,
        State::Finished => End::Ran,
        State::OutcomeUnknown => End::Unknown,
        State::NotRun => End::NotRun,
    };
    let earlier = Earlier {
        end,
        handed_over_at,
        same_burst: burst.is_some_and(|burst| burst.id == burst_id && burst.recent(time, settings)),
    };
    let retry = webagent_native_catalog::retry(wish.tool);
    let repeatable = retry_guard::repeatable(wish.tool, wish.args, &retry);
    let on_purpose = wish.args[REPEAT_ARG].is_string();
    let resend = i64::from(settings.resend_seconds);
    let call = |notice| Call {
        run_id,
        repeated: true,
        notice,
    };
    Ok(
        match repeat::decide(&earlier, repeatable, on_purpose, time, resend) {
            Decision::Attach => Again::Settled(call(None)),
            Decision::Stored => {
                let id = repeat::repeat_id(&seen.run, wish.tool, wish.args);
                Again::Settled(call(Some(format!(
                    "Not run again. To run it again on purpose, add _repeat_of: {id}"
                ))))
            }
            Decision::New { carry } => Again::New(
                carry
                    .then(|| repeat::carried(&seen.run, wish.tool, wish.args, end))
                    .flatten(),
            ),
        },
    )
}

/// The run that carries the call. It has no model plan, instructions or memory: no step of it
/// asks a model.
fn new_run(app: &App, wish: &Wish<'_>, retry_guard: Option<Value>) -> Value {
    let id = uuid();
    let call = json!({"type":"function_call","call_id":format!("oa_{}", id.replace('-', "")),
        "name":wish.tool,"arguments":wish.args.to_string()});
    let mut outside = child_of(wish.from);
    outside["kind"] = json!("call");
    outside["journaled"] = json!(false);
    outside["started_ms"] = json!(wait::millis());
    let mut run = json!({"id":id,"session_id":wish.chat,"agent_id":wish.from.agent_id,
        "requester_user_id":wish.from.user_id,"status":"queued","phase":"tools","parked":true,
        "generation":"","input":[call.clone()],"calls":[call],"call_index":0,"pending":null,
        "batch":null,"turns":0,"model_turn":1,"attempt":0,"loaded_abilities":[],
        "ability_catalog_version":app.abilities.version(),"uncertain":false,"error":null,
        "created_at":now(),"updated_at":now(),"outside":outside});
    if let Some(guard) = retry_guard {
        run["retry_guard"] = guard;
    }
    run
}

/// The person's present access, when the chat is this outside agent's own and everything that
/// allows its work stands. `run` gets what only the chat knows.
async fn admitted(
    app: &App,
    wish: &Wish<'_>,
    run: &mut Value,
    time: i64,
) -> anyhow::Result<Option<LiveAccess>> {
    let (from, store) = (wish.from, &app.store);
    let Some(session) = store.get(&key("session", wish.chat)).await? else {
        return Ok(None);
    };
    if session["status"] != "active" || webagent_storage::revisions::unlisted(&session) {
        return Ok(None);
    }
    // The connection, both switches, the level, the agent and the label of the chat.
    if !allowed(store, &from.user_id, run, &session, time).await? {
        return Ok(None);
    }
    let access = store.live_access(&from.user_id, &from.agent_id).await?;
    Ok(access.admitted().then_some(access))
}

/// The refusal of a call past the unfinished ones a connection or an account may have.
async fn too_many_open(
    app: &App,
    wish: &Wish<'_>,
    settings: &Settings,
) -> anyhow::Result<Option<String>> {
    let store = &app.store;
    let open: Vec<(String, String)> = sqlx::query_as(
        "SELECT r.id,r.status FROM outside_calls c JOIN run_index r ON r.id=c.run_id \
         WHERE c.connection_id=? AND r.status NOT IN ('completed','cancelled','failed')",
    )
    .bind(&wish.from.id)
    .fetch_all(&store.pool)
    .await?;
    let most = settings.max_open_calls as usize;
    if open.len() >= most {
        let mut waiting = 0;
        for (id, status) in open {
            // One whose outcome nobody knows has its answer and holds nothing up.
            if status != "parked" || app.run_fields(&id).await?["status"] != "recovery" {
                waiting += 1;
            }
        }
        if waiting >= most {
            return Ok(Some(format!(
                "{waiting} calls are not finished yet. Read or cancel them with check_request and \
                 cancel_request before you send another one."
            )));
        }
    }
    let limit = app.runtime.read().await.scheduler.max_unresolved_runs;
    let (live, _) = store.admission_counts(wish.chat).await?;
    Ok((live >= limit).then(|| {
        "This account has too much unfinished work. Send the call again when some of it is done."
            .to_owned()
    }))
}

/// The refusal of a call the person's messages or budget have no room for.
async fn allowance_used(
    app: &App,
    from: &Connection,
    access: &LiveAccess,
    new_burst: bool,
) -> Result<Option<String>, ApiError> {
    if new_burst {
        let ceilings = access.owner_totals();
        let limits = enforce_turn_limits(
            app,
            &from.user_id,
            &from.agent_id,
            &access.agent_owner_id,
            &access.capability_level,
            &ceilings,
            access.owner_catalog.paying,
        );
        match limits.await {
            Ok(()) => {}
            Err(error) if error.0 == StatusCode::FORBIDDEN => return Ok(Some(error.1)),
            Err(error) => return Err(error),
        }
    }
    Ok(usage_ledger::refusal(&app.store.app_pool, access).await?)
}

/// The row of a call.
struct Row<'a> {
    run_id: &'a str,
    call_key: &'a str,
    burst_id: &'a str,
    created_at: i64,
}

/// Store the call, its run, its count and the loop's command together. False when the person
/// stopped this outside agent in the meantime; nothing is stored then.
async fn store_call(
    store: &Store,
    wish: &Wish<'_>,
    row: &Row<'_>,
    run: &mut Value,
    new_burst: bool,
) -> anyhow::Result<bool> {
    let mut tx = store.pool.begin_with("BEGIN IMMEDIATE").await?;
    if held(store, &mut tx, wish.from).await?.is_some() {
        return Ok(false);
    }
    // The newest call of a chat stays: it says when a visitor used the chat last.
    sqlx::query(
        "DELETE FROM outside_calls WHERE created_at<? \
         AND created_at<(SELECT MAX(n.created_at) FROM outside_calls n \
         WHERE n.session_id=outside_calls.session_id) \
         AND run_id NOT IN (SELECT id FROM run_index \
         WHERE status NOT IN ('completed','cancelled','failed'))",
    )
    .bind(row.created_at - KEPT_SECONDS)
    .execute(&mut *tx)
    .await?;
    sqlx::query(
        "INSERT INTO outside_calls(run_id,connection_id,session_id,call_key,burst_id,created_at) \
         VALUES(?,?,?,?,?,?)",
    )
    .bind(row.run_id)
    .bind(&wish.from.id)
    .bind(wish.chat)
    .bind(row.call_key)
    .bind(row.burst_id)
    .bind(row.created_at)
    .execute(&mut *tx)
    .await?;
    store.queue_run_in(&mut tx, run).await?;
    if new_burst {
        let (key, count) = turn_record(&wish.from.agent_id, row.burst_id);
        store.write_document(&mut tx, &key, &count).await?;
    }
    let moved = move_label(store, &mut tx, wish.chat, wish.from).await?;
    tx.commit().await?;
    if moved {
        if let Ok(mut cache) = store.context_cache.lock() {
            cache.invalidate(&store.context_cache_key(wish.chat));
        }
    }
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn arguments_that_cannot_be_a_call_are_refused_first() {
        assert!(unusable(&json!({"path":"a"})).is_none());
        assert!(unusable(&json!({"_repeat_of":"oa_1"})).is_none());
        for args in [json!(null), json!([]), json!("x")] {
            assert!(unusable(&args).is_some(), "{args}");
        }
        assert!(unusable(&json!({"_execution_mode":"background"})).is_some());
        assert!(unusable(&json!({"text":"x".repeat(ARGUMENT_BYTES)})).is_some());
    }
}
