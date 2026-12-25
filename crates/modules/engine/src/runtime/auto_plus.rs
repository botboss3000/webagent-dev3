//! Auto-plus counting (docs/auto-plus.md). In chats where a move up would be allowed, count
//! repeated failures of the same step and repeats of the same error, and record, in the
//! background, when the chat would have moved up to Auto-plus, stopped, or come back. Nothing
//! moves yet and nothing new shows in the chat: the rules are in `webagent_auto_plus`, and this
//! module feeds them from the run.
//!
//! Bookkeeping never fails a step: a read or write that fails is logged and dropped.
use super::call_context::CallContext;
use super::ports::ScopedStorage;
use crate::auto_plus_stats::{self as stats, Event};
use anyhow::Result;
use serde_json::{json, Value};
use webagent_access::authority::LiveAccess;
use webagent_auto_plus::{self as ap, Op};

/// Run field holding the operations staged for the chat's record. The run's next save takes
/// it off the run before anything else and applies it in its own transaction, after the run
/// fences passed (`Repository::save_run_inner`): it is never stored on the run, and it counts
/// once or, when that save fails, not at all.
pub const STAGED: &str = "_auto_plus_write";
/// The live settings file, checkout-relative (`live-files.json`).
pub const FILE: &str = ap::FILE;
/// Largest settings file read.
const FILE_LIMIT: u64 = 16 * 1024;

/// The live settings (`config/chat/auto-plus.json`), or the defaults when the file cannot be
/// read (logged once per process; `--validate-assets` refuses an invalid file at release).
pub fn settings() -> ap::Settings {
    static WARNED: std::sync::Once = std::sync::Once::new();
    webagent_configuration::live::parsed(ap::FILE, FILE_LIMIT, parse).unwrap_or_else(|error| {
        WARNED.call_once(|| {
            tracing::warn!(%error, "Auto-plus settings unreadable; using the defaults");
        });
        ap::Settings::default()
    })
}

fn parse(bytes: &[u8]) -> Result<ap::Settings> {
    ap::Settings::parse(std::str::from_utf8(bytes)?).map_err(anyhow::Error::msg)
}

/// `config/chat/auto-plus.json` as `--validate-assets` checks it before a release.
pub fn validate_file(text: &str) -> Result<()> {
    ap::Settings::parse(text)
        .map(|_| ())
        .map_err(anyhow::Error::msg)
}

fn now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_secs())
}

/// `run.auto_plus.<field> = value`.
fn set(run: &mut Value, field: &str, value: Value) {
    if !run["auto_plus"].is_object() {
        run["auto_plus"] = json!({});
    }
    run["auto_plus"][field] = value;
}

/// Add `ops` to the run's staged operations.
fn stage(run: &mut Value, ops: Vec<Op>) {
    if ops.is_empty() {
        return;
    }
    if !run[STAGED].is_array() {
        run[STAGED] = json!([]);
    }
    if let Some(staged) = run[STAGED].as_array_mut() {
        staged.extend(ops.iter().filter_map(|op| serde_json::to_value(op).ok()));
    }
}

/// Take the staged operations off the run (the start of every run save).
pub fn take_staged(run: &mut Value) -> Vec<Op> {
    run.as_object_mut()
        .and_then(|fields| fields.remove(STAGED))
        .map_or_else(Vec::new, |staged| Op::list(&staged))
}

/// A completed model call (a `model_output` save) counts while the step's watch asks for it
/// (an error count or an open window needs the calls), once per model turn.
pub fn note_call(run: &mut Value, ops: &mut Vec<Op>) {
    let turn = json!(super::run::model_turn(run));
    if run["auto_plus"]["counting"] != true
        || run["auto_plus"]["watch"]["calls"] != true
        || run["auto_plus"]["call_turn"] == turn
    {
        return;
    }
    set(run, "call_turn", turn);
    ops.push(Op::Call);
}

/// Whether this step may count: the chat is on Auto and follows its mode's model (no model of
/// its own), it is neither an audit chat nor a compaction-only run, and the requester may use
/// Auto-plus here (the agent owner's plan, docs/auto-plus.md "Who may use it").
fn counting(run: &Value, access: &LiveAccess, context: Option<&CallContext>) -> bool {
    let Some(context) = context else {
        return false;
    };
    run["compaction_only"] != true
        && !super::outside::call(run)
        && run["auto_plus"]["audit"] != true
        && context.mode["execution_mode"] == "auto"
        && run["selection_plan"]["custom_entry_id"].is_null()
        && access.auto_plus_eligible()
}

/// At the top of each step, after its access read: whether this step counts and, while it
/// does, its task and what its results must watch (`run.auto_plus.watch`). The rules decide
/// what a due trigger does (`webagent_auto_plus::at_step`); this release only measures it:
/// a move up opens a shadow window and the chat stays on Auto.
pub async fn at_step<S: ScopedStorage>(
    store: &S,
    run: &mut Value,
    access: &LiveAccess,
    context: Option<&CallContext>,
) {
    // Read only where the step may count. `shadow` on: this release has no moves, so no
    // agent's Auto-plus model is used yet; `moves_per_task` 0 turns Auto-plus off app-wide.
    let settings = counting(run, access, context)
        .then(settings)
        .filter(|settings| settings.shadow && settings.moves_per_task > 0);
    set(run, "counting", json!(settings.is_some()));
    set(run, "watch", Value::Null);
    let Some(settings) = settings else {
        return;
    };
    let sid = run["session_id"].as_str().unwrap_or_default().to_owned();
    let stored = match crate::send_future(store.get(&ap::key(&sid))).await {
        Ok(stored) => stored,
        Err(error) => {
            tracing::warn!(%error, "Auto-plus record unreadable; this step is not counted");
            set(run, "counting", json!(false));
            return;
        }
    };
    let (mut record, replaced) = ap::Record::read(stored);
    if replaced {
        tracing::warn!("Auto-plus record unreadable; the next save starts a fresh one");
    }
    if record.off {
        set(run, "counting", json!(false));
        return;
    }
    let (task, change) = step_task(run, &record);
    let mut ops: Vec<Op> = change.into_iter().collect();
    set(run, "task", json!(task));
    let now = now();
    // Operations staged by an earlier step and not saved yet: decided once per staged batch,
    // so no measurement is doubled, and part of what this step watches.
    let staged = Op::list(&run[STAGED]);
    if staged.is_empty() {
        let (decided, events) = ap::at_step(&record, &task, now, &settings);
        let rows: Vec<Event> = events.iter().map(Event::of).collect();
        let pool = ScopedStorage::application_pool(store);
        for row in rows {
            crate::send_future(stats::record(pool, row)).await;
        }
        ops.extend(decided);
    }
    let seen: Vec<Op> = staged.into_iter().chain(ops.iter().cloned()).collect();
    ap::apply(&mut record, &seen, &settings, now);
    set(
        run,
        "watch",
        serde_json::to_value(record.watch()).unwrap_or(Value::Null),
    );
    stage(run, ops);
}

/// The step's task, and the operation that makes it the chat's task when it is not yet. A typed
/// message starts a task of its own (marked by the chat's message endpoint and the follow-up
/// queue). A notice's wake, an automation, an extension, another agent or a direct message
/// carries on the chat's current task; a chat's first such run starts one.
fn step_task(run: &Value, record: &ap::Record) -> (String, Option<Op>) {
    let task = match run["auto_plus"]["typed_request"].as_str() {
        Some(id) => format!("req:{id}"),
        None => record
            .request
            .clone()
            .unwrap_or_else(|| format!("run:{}", run["id"].as_str().unwrap_or_default())),
    };
    let change = (record.request.as_deref() != Some(task.as_str()))
        .then(|| Op::Request { key: task.clone() });
    (task, change)
}

/// The pending call's arguments: an object, or the JSON text a provider sent.
fn arguments(pending: &Value) -> Value {
    match &pending["arguments"] {
        Value::String(text) => serde_json::from_str(text).unwrap_or(Value::Null),
        Value::Object(_) => pending["arguments"].clone(),
        _ => pending["args"].clone(),
    }
}

/// The step's task (set at the step's start).
fn task_of(run: &Value) -> String {
    run["auto_plus"]["task"].as_str().map_or_else(
        || format!("run:{}", run["id"].as_str().unwrap_or_default()),
        str::to_owned,
    )
}

/// Count the pending call's result (a counting step only): a counted failure, or the success
/// of a watched step. A `file_edit` that only locates counts as the read it is. Build calls
/// count only when their job ends ([`observe_job_end`], [`job_ended`]).
pub fn observe(run: &mut Value, result: &Value) {
    if run["auto_plus"]["counting"] != true {
        return;
    }
    let Some(name) = run["pending"]["name"].as_str().map(str::to_owned) else {
        return;
    };
    let args = arguments(&run["pending"]);
    let tool = crate::tools::scout::judged_as(&name, &args).to_owned();
    let watch: ap::Watch =
        serde_json::from_value(run["auto_plus"]["watch"].clone()).unwrap_or_default();
    let mut turn: ap::Turn =
        serde_json::from_value(run["auto_plus"]["turn"].clone()).unwrap_or_default();
    turn.at(super::run::model_turn(run));
    let op = ap::observe(&tool, &args, result, &watch, &mut turn, &task_of(run));
    set(
        run,
        "turn",
        serde_json::to_value(&turn).unwrap_or(Value::Null),
    );
    if let Some(op) = op {
        stage(run, vec![op]);
    }
}

/// Count the end of the build job the run waited for (its result, before it is appended). A
/// job counts once, whichever path reports its end: the record keeps the counted job ids.
pub fn observe_job_end(run: &mut Value, result: &Value) {
    if run["auto_plus"]["counting"] != true {
        return;
    }
    let args = arguments(&run["pending"]);
    if let Some(op) = ap::observe_job(&args, &result["output"], &task_of(run)) {
        stage(run, vec![op]);
    }
}

/// What a call that goes on in the background carries for Auto-plus: the step's counting
/// and task (`Null` when the step did not count), kept on the background task record.
pub fn detach_tag(run: &Value) -> Value {
    if run["auto_plus"]["counting"] != true {
        return Value::Null;
    }
    json!({"counting":true,"task":task_of(run)})
}

/// The counting a background task carries ([`detach_tag`]): its task, unless it did not
/// count or a session stop made it quiet.
fn tagged(task: &Value) -> Option<(String, String)> {
    let tag = &task["auto_plus"];
    if tag["counting"] != true || task["quiet"] == true {
        return None;
    }
    let sid = task["session_id"].as_str().filter(|sid| !sid.is_empty())?;
    Some((
        sid.to_owned(),
        tag["task"].as_str().unwrap_or_default().to_owned(),
    ))
}

/// Whether a result that arrives in the background still counts: a person may have moved the
/// chat to another mode or picked a model for it while the call ran. A chat that never stored a
/// mode keeps the one its step counted in; a failed read counts nothing.
async fn still_counting<S: ScopedStorage>(store: &S, sid: &str) -> bool {
    let mode = crate::send_future(store.get(&format!("session_mode:{sid}"))).await;
    let own = crate::send_future(store.get(&format!("session_chat_controls:{sid}"))).await;
    let (Ok(mode), Ok(own)) = (mode, own) else {
        return false;
    };
    mode.as_ref().is_none_or(|mode| {
        mode["execution_mode"]
            .as_str()
            .is_none_or(|id| id == "auto")
    }) && !own.is_some_and(|own| own["entry_id"].is_string())
}

/// Count the end of a build job that went on in the background after its run moved on
/// (`follow_detached_builds`), in its own transaction under the database's write lock.
pub async fn job_ended<S: ScopedStorage>(store: &S, task: &Value, pending: &Value, result: &Value) {
    let Some((sid, owner)) = tagged(task) else {
        return;
    };
    if !crate::send_future(still_counting(store, &sid)).await {
        return;
    }
    let Some(op) = ap::observe_job(&arguments(pending), &result["output"], &owner) else {
        return;
    };
    if let Err(error) = crate::send_future(update(store, &sid, Decide::Ops(vec![op]))).await {
        tracing::warn!(%error, "Auto-plus job end not counted");
    }
}

/// Count the result of a call that went on in the background (a message arrived while it
/// ran): once per background task, against the record as it is when the result arrives.
pub async fn background_ended<S: ScopedStorage>(store: &S, task: &Value) {
    let Some((sid, owner)) = tagged(task) else {
        return;
    };
    if !crate::send_future(still_counting(store, &sid)).await {
        return;
    }
    let (Some(id), Some(name)) = (task["id"].as_str(), task["name"].as_str()) else {
        return;
    };
    let args = arguments(&json!({"arguments":task["arguments"]}));
    let tool = crate::tools::scout::judged_as(name, &args).to_owned();
    let decide = Decide::Observe {
        tool,
        args,
        result: task["result"].clone(),
        owner,
        id: id.to_owned(),
    };
    let outcome = crate::send_future(update(store, &sid, decide)).await;
    if let Err(error) = outcome {
        tracing::warn!(%error, "Auto-plus background result not counted");
    }
}

/// What [`update`] applies, as owned data: a closure borrowing the record across the update's
/// awaits made the run future's `Send` proof fail at `tokio::spawn` (rustc's higher-ranked
/// lifetime limit), so the choice is a plain value decided by a plain function.
enum Decide {
    Ops(Vec<Op>),
    /// A background call's result, counted once per background task `id`.
    Observe {
        tool: String,
        args: Value,
        result: Value,
        owner: String,
        id: String,
    },
}

impl Decide {
    fn ops(self, record: &ap::Record) -> Vec<Op> {
        match self {
            Self::Ops(ops) => ops,
            Self::Observe {
                tool,
                args,
                result,
                owner,
                id,
            } => {
                let watch = record.watch();
                ap::observe(
                    &tool,
                    &args,
                    &result,
                    &watch,
                    &mut ap::Turn::default(),
                    &owner,
                )
                .map(|op| op.once_as(&id))
                .into_iter()
                .collect()
            }
        }
    }
}

/// Apply the operations `decide` gives for chat `sid`'s record (a fresh one when none is
/// stored) in a transaction of its own, under the database's write lock, so it never loses a
/// run save's change and a run save never loses it.
async fn update<S: ScopedStorage>(store: &S, sid: &str, decide: Decide) -> Result<()> {
    let key = ap::key(sid);
    let mut tx = ScopedStorage::user_pool(store).begin().await?;
    // The write lock first (taken even when no row matches), so the read below is the latest
    // committed record.
    sqlx::query("UPDATE docs SET key=key WHERE key=?")
        .bind(&key)
        .execute(&mut *tx)
        .await?;
    let raw: Option<Vec<u8>> = sqlx::query_scalar("SELECT value FROM docs WHERE key=?")
        .bind(&key)
        .fetch_optional(&mut *tx)
        .await?;
    let stored = raw.map(|raw| store.unseal(&raw)).transpose()?;
    let (mut record, _) = ap::Record::read(stored);
    if record.off {
        return Ok(());
    }
    let ops = decide.ops(&record);
    if ops.is_empty() {
        return Ok(());
    }
    ap::apply(&mut record, &ops, &settings(), now());
    crate::send_future(store.write_document(&mut tx, &key, &record.to_value())).await?;
    tx.commit().await?;
    store.invalidate(&[key]);
    Ok(())
}

/// Apply the operations a run staged to its chat's record, in the run save's transaction
/// after every run fence passed, so they commit with the run or not at all. A failure is
/// logged and the operations are dropped: it never fails the save.
pub async fn apply_in<R: crate::ports::Records>(
    records: &R,
    tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    sid: &str,
    ops: &[Op],
) {
    if ops.is_empty() {
        return;
    }
    let key = ap::key(sid);
    let result: Result<()> = async {
        let raw: Option<Vec<u8>> = sqlx::query_scalar("SELECT value FROM docs WHERE key=?")
            .bind(&key)
            .fetch_optional(&mut **tx)
            .await?;
        let stored = raw.map(|raw| records.unseal(&raw)).transpose()?;
        let (mut record, _) = ap::Record::read(stored);
        ap::apply(&mut record, ops, &settings(), now());
        crate::send_future(records.write_document(tx, &key, &record.to_value())).await
    }
    .await;
    if let Err(error) = result {
        tracing::warn!(%error, "Auto-plus counts not saved");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn counting_run() -> Value {
        json!({"id":"r1","session_id":"s1","model_turn":3,
            "auto_plus":{"counting":true,"task":"req:m1",
                "watch":{"steps":["shell||cargo test"],"tools":[],"calls":true}}})
    }

    fn call(run: &mut Value, name: &str, arguments: Value, result: Value) {
        run["pending"] = json!({"name":name,"arguments":arguments.to_string()});
        observe(run, &result);
    }

    fn staged(run: &Value) -> Vec<Op> {
        Op::list(&run[STAGED])
    }

    #[test]
    fn a_typed_message_starts_a_task_and_other_runs_carry_it_on() {
        let mut record = ap::Record::default();
        // A chat's first run without a typed message starts the chat's task.
        let (task, change) = step_task(&json!({"id":"r1"}), &record);
        assert_eq!(task, "run:r1");
        assert_eq!(
            change,
            Some(Op::Request {
                key: "run:r1".into()
            })
        );
        // An automation's next firing or a notice's wake carries it on: no fresh budget.
        record.request = Some("run:r1".into());
        assert_eq!(
            step_task(&json!({"id":"r2"}), &record),
            ("run:r1".into(), None)
        );
        // A typed message starts a task of its own, once.
        let typed = json!({"id":"r3","auto_plus":{"typed_request":"r3"}});
        let (task, change) = step_task(&typed, &record);
        assert_eq!(task, "req:r3");
        assert_eq!(
            change,
            Some(Op::Request {
                key: "req:r3".into()
            })
        );
        record.request = Some(task);
        assert_eq!(step_task(&typed, &record), ("req:r3".into(), None));
    }

    #[test]
    fn failures_count_once_per_step_and_error_each_turn() {
        let mut run = counting_run();
        let failed = json!({"status":"failed","output":"error[E0308]: mismatched types\n"});
        call(
            &mut run,
            "shell",
            json!({"command":"cargo test"}),
            failed.clone(),
        );
        call(
            &mut run,
            "shell",
            json!({"command":"cargo test"}),
            failed.clone(),
        );
        let ops = staged(&run);
        assert_eq!(
            ops.len(),
            1,
            "a parallel repeat in one turn counts once: {ops:?}"
        );
        let Op::Failure {
            task,
            step,
            count_step,
            error,
            ..
        } = &ops[0]
        else {
            panic!("{ops:?}");
        };
        assert_eq!(
            (task.as_str(), step.as_str(), *count_step),
            ("req:m1", "shell||cargo test", true)
        );
        assert_eq!(
            error.as_ref().map(|seen| seen.class.as_str()),
            Some("rustc:E0308")
        );
        // The next turn counts again.
        run["model_turn"] = json!(4);
        call(&mut run, "shell", json!({"command":"cargo test"}), failed);
        assert_eq!(staged(&run).len(), 2);
    }

    #[test]
    fn only_counting_steps_count_and_only_watched_steps_succeed() {
        let mut run = counting_run();
        let ok = json!({"status":"success","output":"ok"});
        call(
            &mut run,
            "file_read",
            json!({"path":"/code/a.rs"}),
            ok.clone(),
        );
        assert!(
            staged(&run).is_empty(),
            "a step never counted is not watched"
        );
        call(
            &mut run,
            "shell",
            json!({"command":"cargo test"}),
            ok.clone(),
        );
        assert!(matches!(&staged(&run)[..], [Op::Success { .. }]));
        let mut quiet = counting_run();
        quiet["auto_plus"]["counting"] = json!(false);
        call(
            &mut quiet,
            "shell",
            json!({"command":"cargo test"}),
            json!({"status":"failed"}),
        );
        assert!(staged(&quiet).is_empty());
        // Build calls count only when their job ends.
        let mut run = counting_run();
        call(
            &mut run,
            "build_work",
            json!({"action":"status"}),
            json!({"status":"failed"}),
        );
        assert!(staged(&run).is_empty());
    }

    #[test]
    fn a_file_edit_that_only_locates_counts_as_a_read() {
        let mut run = counting_run();
        let missing = json!({"status":"failed","error_kind":"ambiguous_match","output":"x"});
        call(
            &mut run,
            "file_edit",
            json!({"path":"src/a.rs","locate":"fn x"}),
            missing,
        );
        let ops = staged(&run);
        let [Op::Failure { step, .. }] = &ops[..] else {
            panic!("{ops:?}");
        };
        assert!(step.starts_with("file_read|"), "{step}");
    }

    #[test]
    fn a_job_end_counts_once_for_test_and_compile_failures_only() {
        let mut run = counting_run();
        run["pending"] = json!({"name":"build_work",
            "arguments":{"action":"check","check":"test:x","broker_id":"t-1"}});
        let failed = json!({"status":"success","output":{"job_id":"j1","status":"failed",
            "failure_kind":"test","failing_tests":["x::y"]}});
        observe_job_end(&mut run, &failed);
        let ops = staged(&run);
        let [Op::Failure {
            task,
            step,
            job,
            error,
            ..
        }] = &ops[..]
        else {
            panic!("{ops:?}");
        };
        assert_eq!(
            (task.as_str(), step.as_str(), job.as_deref()),
            ("req:m1", "job|check|test:x", Some("j1"))
        );
        assert!(error.is_some());
        // A failure the agent did not cause (here, no kind) and a stalled job are no ends.
        for output in [
            json!({"job_id":"j2","status":"failed","failure_kind":"dependency"}),
            json!({"job_id":"j3","status":"stalled"}),
        ] {
            let mut run = counting_run();
            run["pending"] = json!({"name":"build_work","arguments":{"action":"wait"}});
            observe_job_end(&mut run, &json!({"status":"success","output":output}));
            assert!(staged(&run).is_empty());
        }
    }

    #[test]
    fn staged_operations_leave_the_run_and_calls_count_once_per_turn() {
        let mut run = counting_run();
        let mut ops = Vec::new();
        note_call(&mut run, &mut ops);
        note_call(&mut run, &mut ops);
        assert_eq!(ops, [Op::Call]);
        let mut idle = counting_run();
        idle["auto_plus"]["watch"]["calls"] = json!(false);
        note_call(&mut idle, &mut ops);
        assert_eq!(ops, [Op::Call], "no count or window: calls are not counted");
        stage(&mut run, vec![Op::ClosedReported]);
        assert_eq!(take_staged(&mut run), [Op::ClosedReported]);
        assert!(run.get(STAGED).is_none());
        assert!(take_staged(&mut run).is_empty());
    }

    #[test]
    fn a_background_call_carries_its_steps_counting_unless_stopped() {
        let run = counting_run();
        let tag = detach_tag(&run);
        assert_eq!(tag, json!({"counting":true,"task":"req:m1"}));
        let mut task = json!({"session_id":"s1","auto_plus":tag});
        assert_eq!(tagged(&task), Some(("s1".to_owned(), "req:m1".to_owned())));
        task["quiet"] = json!(true);
        assert_eq!(tagged(&task), None);
        let mut idle = counting_run();
        idle["auto_plus"]["counting"] = json!(false);
        assert!(detach_tag(&idle).is_null());
        assert_eq!(tagged(&json!({"session_id":"s1"})), None);
    }

    #[test]
    fn the_shipped_settings_file_is_valid() {
        let text = std::fs::read_to_string(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../../..")
                .join(ap::FILE),
        )
        .unwrap();
        validate_file(&text).unwrap();
        assert!(validate_file("{\"step_failures\":1}").is_err());
    }
}
