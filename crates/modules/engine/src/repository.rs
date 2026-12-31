//! Engine-owned run checkpoints, generation/lease fencing and durable dispatcher protocol.
//! All foreign-owner effects use the caller's existing SQL transaction.
use crate::partition::{Member, MemberState};
use crate::ports::{AdmissionEffects, ChatEffects, NotificationEffects, Records, UsageEffects};
use crate::runtime::step_counters::{RunTime, RunTimer};
use anyhow::{anyhow, Result};
use serde_json::{json, Value};
use sqlx::{Row, SqlitePool};

/// A compaction source may exceed the summary-source limit: the planner shortens its tool
/// outputs for the summary prompt, while the recall segment keeps them whole. It still fits
/// in the largest context a run can send.
const MAX_COMPACTION_SOURCE_BYTES: usize = 4_194_304;

/// A run parked on an approval is indexed as `parked` until it ends, so the
/// one-open-run-per-conversation checks let the conversation start its next run. Once
/// decided it is `queued` again and indexed as such, or the scheduler never claims it.
fn index_status(run: &Value) -> &str {
    let status = run["status"].as_str().unwrap_or("failed");
    if run["parked"] == true
        && !matches!(
            status,
            "completed" | "cancelled" | "failed" | "queued" | "running"
        )
    {
        "parked"
    } else {
        status
    }
}
/// Run statuses that still move without the user. `paused`, `stopped` and `recovery` wait
/// for a restore or the user. `waiting_gate` is listed for the gate checks that name it.
/// (`parked` is not a status: the index files a parked run under it whatever its status
/// other than queued, running or finished, see `index_status`.)
pub const LIVE_STATUSES: [&str; 5] = [
    "queued",
    "running",
    "waiting_approval",
    "waiting_gate",
    "waiting_external",
];
/// What the admin and user status views list besides recent runs: live runs and runs
/// waiting for a recovery decision.
pub const STATUS_VIEW_RUNS: [&str; 6] = [
    "queued",
    "running",
    "waiting_approval",
    "waiting_gate",
    "waiting_external",
    "recovery",
];
/// Unfinished index statuses that wait for the user or a restore (not live).
pub const WAITING_STATUSES: [&str; 3] = ["paused", "stopped", "recovery"];
/// Finished statuses; such a run never changes again.
pub const FINISHED_STATUSES: [&str; 3] = ["completed", "cancelled", "failed"];
/// Notification shown when an external effect may have happened before the run ended.
/// A loop member row younger than this (seconds) is live; the heartbeat writes every 2 s.
pub const MEMBER_FRESH_SECONDS: i64 = 10;

/// [`Repository::changed_runs`]: a chat's newest runs, with only the changed ones decrypted.
#[derive(Clone, Debug, Default)]
pub struct ChangedRuns {
    /// The database copy's change value (`run_changes_instance`).
    pub instance: String,
    /// The change clock the window was read at.
    pub clock: i64,
    /// The newest 100 run ids, newest first.
    pub window: Vec<String>,
    /// The views of the window's runs written after the reader's clock, in window order.
    pub views: Vec<Value>,
}

/// A claimed run's lease as the plain run index records it (`None` when the run has no row).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RunLease {
    /// When the lease ends (unix seconds).
    pub until: Option<i64>,
    /// The loop process (its member owner id) that holds it.
    pub owner: Option<String>,
}

const UNCERTAIN_NOTE: &str = "May have partly run; check before retrying";

/// Which usage-limit wait of which run a save records (`run:wait`), or none before any wait.
fn usage_resume_mark(run: &Value) -> Option<String> {
    let waits = run["usage_resets"].as_u64().filter(|waits| *waits > 0)?;
    Some(format!("{}:{waits}", run["id"].as_str()?))
}

#[cfg(test)]
mod usage_resume_tests {
    use serde_json::json;

    /// Each wait of a run gets its own mark, so it counts once however often the run is saved.
    #[test]
    fn each_usage_wait_of_a_run_has_one_mark() {
        assert_eq!(super::usage_resume_mark(&json!({"id":"r"})), None);
        assert_eq!(
            super::usage_resume_mark(&json!({"id":"r","usage_resets":0})),
            None
        );
        assert_eq!(
            super::usage_resume_mark(&json!({"id":"r","usage_resets":1})).as_deref(),
            Some("r:1")
        );
        assert_eq!(
            super::usage_resume_mark(&json!({"id":"r","usage_resets":2})).as_deref(),
            Some("r:2")
        );
    }
}

/// The session flag a settled run leaves: the closing status after a normal finish,
/// `waiting` while it waits for its payer's balance, `error` or `stopped` otherwise. Live and approval states return `None`; the session
/// lists read those from the run itself.
/// Whether `run` was published with its status (flag and note) still to come.
pub(crate) fn closing_left_pending(run: &Value) -> bool {
    run["status"] == "completed" && run["closing"].is_null() && run["closing_pending"].is_object()
}

fn session_flag(run: &Value) -> Option<Value> {
    let status = run["status"].as_str()?;
    let system = |flag: &str, note: Value| json!({"flag":flag,"flag_source":"system","notification":note,"notification_pending":false,"flag_run_id":run["id"]});
    let error = || {
        run["error"]
            .as_str()
            .filter(|text| !text.is_empty())
            .map_or(Value::Null, |text| {
                // Every reader of the session list and stream sees this note: the public text,
                // never the raw error, which can be the operator-only cause.
                let public = crate::runtime::failure::public_error(text);
                json!(public.chars().take(200).collect::<String>())
            })
    };
    Some(match status {
        // Before the Run status call answers, only the code-decided flag (or none) shows and
        // the note is pending.
        "completed" if run["closing"].is_null() && run["closing_pending"].is_object() => {
            let flag = &run["closing_pending"]["flag"];
            let source = if flag.is_null() {
                Value::Null
            } else {
                json!("system")
            };
            json!({"flag":flag,"flag_source":source,"notification":Value::Null,
                "notification_pending":true,"flag_run_id":run["id"]})
        }
        "completed" => {
            let flag = &run["closing"]["flag"];
            let source = if flag.is_null() {
                Value::Null
            } else if run["closing"]["fallback"] == true || run["closing"]["code_flag"] == true {
                json!("system")
            } else {
                json!("agent")
            };
            json!({"flag":flag,"flag_source":source,"notification":run["closing"]["notification"],
                "notification_pending":false,"flag_run_id":run["id"]})
        }
        "failed" | "paused" | "rejected" | "unavailable" | "stopped" | "cancelled"
            if run["uncertain"] == true =>
        {
            system("error", json!(UNCERTAIN_NOTE))
        }
        // It waits for its payer's balance or plan; nothing went wrong.
        "paused" if crate::balance_wait::waiting(run).is_some() => system("waiting", error()),
        "failed" | "paused" | "rejected" | "unavailable" => system("error", error()),
        // A stop keeps its reason (user interrupt, access change) as the notification.
        "stopped" | "cancelled" => system("stopped", error()),
        _ => return None,
    })
}

#[cfg(test)]
mod session_flag_tests {
    use super::*;
    #[test]
    fn settled_runs_map_to_agent_or_system_flags() {
        let done = json!({"id":"r","status":"completed",
            "closing":{"flag":"waiting","notification":"Build running","fallback":false}});
        let flag = session_flag(&done).unwrap();
        assert_eq!(flag["flag"], "waiting");
        assert_eq!(flag["flag_source"], "agent");
        assert_eq!(flag["notification"], "Build running");
        assert_eq!(flag["flag_run_id"], "r");
        let fallback = json!({"id":"r","status":"completed",
            "closing":{"flag":"unflagged","fallback":true}});
        assert_eq!(session_flag(&fallback).unwrap()["flag_source"], "system");
        let plain = session_flag(&json!({"id":"r","status":"completed"})).unwrap();
        assert!(plain["flag"].is_null() && plain["flag_source"].is_null());
        let failed = session_flag(&json!({"id":"r","status":"failed","error":"Boom"})).unwrap();
        assert_eq!(
            (failed["flag"].as_str(), failed["notification"].as_str()),
            (Some("error"), Some(crate::runtime::failure::NEEDS_ADMIN))
        );
        // A raw operator-only cause never becomes the session's note.
        let paused = session_flag(&json!({"id":"r","status":"paused",
            "error":"Paused after 3 failed attempts: socket closed"}))
        .unwrap();
        assert!(!paused.to_string().contains("socket closed"));
        // A run that waits for its payer's balance is no error, until something else is unclear.
        let mut waits = json!({"id":"r","status":"paused",
            "error":webagent_models::catalog_switch::READER_TEXT,
            "balance_wait":{"wait":1,"since":1,"reason":"UsedUp","owner":true}});
        let flag = session_flag(&waits).unwrap();
        assert_eq!(
            (&flag["flag"], &flag["flag_source"], &flag["notification"]),
            (&json!("waiting"), &json!("system"), &waits["error"])
        );
        waits["uncertain"] = json!(true);
        assert_eq!(session_flag(&waits).unwrap()["flag"], "error");
        waits["uncertain"] = json!(false);
        // Continued, then paused for something else before a model answered.
        waits["balance_wait"]["resumed"] = json!(true);
        assert_eq!(session_flag(&waits).unwrap()["flag"], "error");
        let stop = session_flag(&json!({"id":"r","status":"stopped",
            "error":"Provider request interrupted"}))
        .unwrap();
        assert_eq!(stop["flag"], "stopped");
        let uncertain =
            session_flag(&json!({"id":"r","status":"stopped","uncertain":true})).unwrap();
        assert_eq!(
            (
                uncertain["flag"].as_str(),
                uncertain["notification"].as_str()
            ),
            (Some("error"), Some(UNCERTAIN_NOTE))
        );
        for live in [
            "running",
            "queued",
            "waiting_approval",
            "recovery",
            "waiting_external",
        ] {
            assert!(
                session_flag(&json!({"id":"r","status":live})).is_none(),
                "{live}"
            );
        }
    }
}
// The tool-use counters a run adds as it ends (tables and SQL owned by the storage crate).
/// The `run_index` statuses the scheduler's pass acts on, as one SQL list, shared with the
/// `dispatch_work` triggers in the storage crate: [`Repository::scheduler_runs`],
/// [`Repository::scheduler_has_work`] and the triggers cannot drift apart.
use webagent_storage::scheduler_statuses;
use webagent_storage::tool_use::{self, TOOL_USE_COUNTERS};

pub struct Repository<'a, R, H, Q, N, U> {
    pub(crate) root: &'a std::path::Path,
    pub(crate) pool: &'a SqlitePool,
    pub(crate) app_pool: &'a SqlitePool,
    pub(crate) agent_id: &'a str,
    pub(crate) records: &'a R,
    pub(crate) chat: &'a H,
    pub(crate) admission: &'a Q,
    pub(crate) notifications: &'a N,
    pub(crate) usage: &'a U,
}
impl<
        'a,
        R: Records,
        H: ChatEffects,
        Q: AdmissionEffects,
        N: NotificationEffects,
        U: UsageEffects,
    > Repository<'a, R, H, Q, N, U>
{
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        root: &'a std::path::Path,
        pool: &'a SqlitePool,
        app_pool: &'a SqlitePool,
        agent_id: &'a str,
        records: &'a R,
        chat: &'a H,
        admission: &'a Q,
        notifications: &'a N,
        usage: &'a U,
    ) -> Self {
        Self {
            root,
            pool,
            app_pool,
            agent_id,
            records,
            chat,
            admission,
            notifications,
            usage,
        }
    }
    pub async fn read_run(&self, rid: &str) -> Result<Option<Value>> {
        let mut tx = self.pool.begin().await?;
        let raw: Option<Vec<u8>> = sqlx::query_scalar("SELECT value FROM docs WHERE key=?")
            .bind(format!("run:{rid}"))
            .fetch_optional(&mut *tx)
            .await?;
        let value = match raw {
            Some(raw) => Some(self.records.decode_document(&mut tx, &raw).await?),
            None => None,
        };
        tx.commit().await?;
        Ok(value)
    }
    pub fn index_run<'s, 'tx>(
        &'s self,
        tx: &'s mut sqlx::Transaction<'tx, sqlx::Sqlite>,
        run: &'s Value,
    ) -> impl std::future::Future<Output = Result<()>> + Send + 's + use<'s, 'tx, R, H, Q, N, U>
    where
        'tx: 's,
    {
        self.index_run_after(tx, run, true)
    }
    /// [`Self::index_run`] for a writer that read the stored run before writing it in this
    /// transaction: `notice_possible` is false only when that stored run could not carry a
    /// failure notice ([`notice_shown`] false), so a notice row cannot exist and the DELETE
    /// of one is skipped (statement reduction S2, T7). Every writer that changes a run's
    /// status, error or `uncertain` also syncs its notice here, so the stored run's state
    /// tells whether a notice row exists; writers without that read pass `true`.
    pub fn index_run_after<'s, 'tx>(
        &'s self,
        tx: &'s mut sqlx::Transaction<'tx, sqlx::Sqlite>,
        run: &'s Value,
        notice_possible: bool,
    ) -> impl std::future::Future<Output = Result<()>> + Send + 's + use<'s, 'tx, R, H, Q, N, U>
    where
        'tx: 's,
    {
        webagent_boundary::future(async move {
            crate::send_future(sqlx::query("INSERT INTO run_index(id,session_id,status,updated_at,enqueue_seq) VALUES(?,?,?,?,(SELECT COALESCE(MAX(enqueue_seq),0)+1 FROM run_index)) ON CONFLICT(id) DO UPDATE SET status=excluded.status,updated_at=excluded.updated_at,enqueue_seq=COALESCE(run_index.enqueue_seq,excluded.enqueue_seq)")
            .bind(run["id"].as_str().ok_or_else(||anyhow!("Invalid run"))?).bind(run["session_id"].as_str().unwrap_or(""))
            .bind(index_status(run)).bind(run["updated_at"].as_i64().unwrap_or(0)).execute(&mut **tx)).await?;
            crate::send_future(self.sync_run_notice(tx, run, notice_possible)).await?;
            crate::send_future(self.sync_session_flag(tx, run)).await?;
            crate::send_future(self.sync_usage_resume(tx, run)).await?;
            // Session totals advance in the same transaction as the run. Re-saving
            // a run contributes only its delta, so retries and recovery cannot double-count.
            let new_usage = crate::send_future(self.usage.stage_run_usage_in(tx, run)).await?;
            crate::send_future(self.notifications.sync_person_requests(tx, run)).await?;
            // `requester_user_id` with `pending` lets the chat's run rows tell who may decide an
            // approval without reading the full run; the key is present even when null, so its
            // absence marks a view written before it (the projection then reads the run).
            // `provider_retry_at` lets the chat count down to a queued retry's next attempt;
            // `public_error` is the text every reader may see (failure::public_error).
            let view = serde_json::json!({"requester_user_id":run["requester_user_id"],"usage":new_usage,"compaction_usage":crate::output::public_compaction_usage(run),"status_usage":crate::output::public_status_usage(run),"model":crate::output::public_run_model(run),"attachments":run["attachments"],"run_revision":run["run_revision"],"context_assembly_report":run["context_assembly_report"],"context_controls":run["context_controls"],"compactions":run["compactions"],"dispatch_mode":run["dispatch_mode"],"chat_model_revision":run["chat_model_revision"],"id":run["id"],"session_id":run["session_id"],"status":run["status"],"error":run["error"],
            "public_error":run["error"].as_str().map(crate::runtime::failure::public_error),
            "provider_retry_at":run["provider_retry_at"],
            // The time only: many readers of a view check nothing, and the reason is the payer's.
            "balance_since":crate::balance_wait::waiting(run).map(|mark| mark.since),
            "pending":run["pending"],"uncertain":run["uncertain"],"turns":run["turns"],"phase":run["phase"],"created_at":run["created_at"],"updated_at":run["updated_at"],"parked":run["parked"],
            "run_health":run["run_health"],"compaction_only":run["compaction_only"],
            "closing_pending":closing_left_pending(run),
            // The saved status's next prompts, for the composer's run-activity control.
            "suggestions":run["closing"]["suggestions"]});
            crate::send_future(sqlx::query("INSERT INTO docs(key,value) VALUES(?,?) ON CONFLICT(key) DO UPDATE SET value=excluded.value")
            .bind(format!("run_view:{}",run["id"].as_str().unwrap())).bind(self.records.encode_user_record(&view)?).execute(&mut **tx)).await?;
            Ok(())
        })
    }

    /// Keeps a failed or error-stopped run's notice as a chat row, so it holds its place in the
    /// transcript and survives reload. It is written to `chat` only: model context is built from
    /// `interactions`, and model chat pages exclude `notice` rows. A run that leaves that state
    /// (retry, resume) loses its notice.
    fn sync_run_notice<'s, 'tx>(
        &'s self,
        tx: &'s mut sqlx::Transaction<'tx, sqlx::Sqlite>,
        run: &'s Value,
        notice_possible: bool,
    ) -> impl std::future::Future<Output = Result<()>> + Send + 's + use<'s, 'tx, R, H, Q, N, U>
    where
        'tx: 's,
    {
        webagent_boundary::future(async move {
            let rid = run["id"].as_str().ok_or_else(|| anyhow!("Invalid run"))?;
            let status = run["status"].as_str().unwrap_or("");
            let error = run["error"].as_str().filter(|error| !error.is_empty());
            let id = format!("notice:{rid}");
            if notice_shown(run) {
                // An operator-approvable fix travels with the notice so a reload shows it.
                use crate::runtime::failure;
                // Everyone reads `error`; `detail` (the full cause) is sent only to agent
                // operators and installation administrators.
                let shown_error = error.map(failure::public_error);
                let mut content = serde_json::json!({"status": status, "error": shown_error});
                let detail = if error.is_some_and(failure::unreachable_class) {
                    run["unreachable_detail"].as_str()
                } else {
                    // An operator-only detail recorded for this exact error comes first.
                    error
                        .and_then(|raw| failure::operator_detail(run, raw))
                        .or_else(|| error.filter(|raw| Some(*raw) != shown_error))
                };
                if let Some(detail) = detail {
                    content["detail"] = json!(detail);
                }
                if run["context_remedy"].is_object() {
                    content["remedy"] = run["context_remedy"].clone();
                }
                let contact = run["admin_contact"].as_str();
                if let Some(email) = contact {
                    content["contact"] = json!(email);
                }
                // These need a different next step than "write a new message".
                match error {
                    Some(failure::MODEL_UNREACHABLE) => {
                        content["guidance"] = json!(failure::model_unreachable_guidance(contact));
                    }
                    Some(raw) if failure::needs_admin(raw) => {
                        content["guidance"] = json!(failure::contact_administrator(contact));
                    }
                    _ => {}
                }
                // A stop a human can reactivate without writing a message: the Resume button
                // re-runs the run's message on the session's current model. Only a stop, or a
                // failure marked safe to resume, offers it; the endpoint re-checks ownership,
                // uncertainty and state before acting.
                if run["uncertain"] != true
                    && (status == "stopped" || run["provider_recovery"]["safe_to_resume"] == true)
                {
                    content["resumable"] = json!(true);
                }
                crate::send_future(sqlx::query("INSERT INTO chat(id,session_id,run_id,role,content,created_at) VALUES(?,?,?,'notice',?,strftime('%s','now')) ON CONFLICT(id) DO UPDATE SET content=excluded.content")
                    .bind(id.clone()).bind(run["session_id"].as_str().unwrap_or("").to_owned()).bind(rid.to_owned())
                    .bind(self.records.encode_user_record(&content)?).execute(&mut **tx)).await?;
            } else if notice_possible {
                crate::send_future(
                    sqlx::query("DELETE FROM chat WHERE id=? AND role='notice'")
                        .bind(id)
                        .execute(&mut **tx),
                )
                .await?;
            }
            Ok(())
        })
    }

    /// When a run settles, write its session flag, notification and run ID on the session
    /// record the session lists read. A changed flag arrives undismissed; an unchanged one
    /// (the same run saved again) keeps its dismissal. A new run clears the manual settled mark
    /// (the run the person settled while it was live keeps it until its own flag is written).
    fn sync_session_flag<'s, 'tx>(
        &'s self,
        tx: &'s mut sqlx::Transaction<'tx, sqlx::Sqlite>,
        run: &'s Value,
    ) -> impl std::future::Future<Output = Result<()>> + Send + 's + use<'s, 'tx, R, H, Q, N, U>
    where
        'tx: 's,
    {
        async move {
            let flag = session_flag(run);
            let live = matches!(
                run["status"].as_str(),
                Some(
                    "queued"
                        | "running"
                        | "waiting_approval"
                        | "waiting_gate"
                        | "waiting_external"
                        | "recovery"
                        | "ready"
                        | "resuming"
                )
            );
            if flag.is_none() && !live {
                return Ok(());
            }
            let sid = run["session_id"].as_str().unwrap_or("");
            let key = format!("session:{sid}");
            let Some(mut session) =
                crate::send_future(self.records.session_record_in(tx, sid)).await?
            else {
                return Ok(());
            };
            let mut changed = false;
            if live
                && session["settled"] == true
                && session["settled_run_id"].as_str() != run["id"].as_str()
            {
                session["settled"] = json!(false);
                session["settled_run_id"] = Value::Null;
                changed = true;
            }
            if let Some(flag) = flag {
                // A status that arrives after publication never replaces a newer run's flag.
                let late = run["closing_late"] == true
                    && !session["flag_run_id"].is_null()
                    && session["flag_run_id"] != run["id"];
                let unchanged = [
                    "flag",
                    "flag_source",
                    "notification",
                    "notification_pending",
                    "flag_run_id",
                ]
                .iter()
                .all(|field| session[*field] == flag[*field]);
                if !late && !unchanged {
                    for (field, value) in flag.as_object().into_iter().flatten() {
                        session[field] = value.clone();
                    }
                    session["flag_set_at"] = json!(crate::now());
                    session["flag_dismissed"] = json!(false);
                    let late_after_settle = run["closing_late"] == true
                        && session["settled_run_id"].is_null();
                    if !late_after_settle
                        && (session["settled"] == true || !session["settled_run_id"].is_null())
                    {
                        session["settled"] = json!(false);
                        session["settled_run_id"] = Value::Null;
                    }
                    changed = true;
                }
            }
            if changed {
                crate::send_future(
                    sqlx::query("UPDATE docs SET value=? WHERE key=?")
                        .bind(self.records.encode_user_record(&session)?)
                        .bind(&key)
                        .execute(&mut **tx),
                )
                .await?;
            }
            Ok(())
        }
    }

    /// Count a usage-limit wait on the session once, so the bridge history revision it raises
    /// makes the resumed call, and every later one, use one fresh harness session.
    fn sync_usage_resume<'s, 'tx>(
        &'s self,
        tx: &'s mut sqlx::Transaction<'tx, sqlx::Sqlite>,
        run: &'s Value,
    ) -> impl std::future::Future<Output = Result<()>> + Send + 's + use<'s, 'tx, R, H, Q, N, U>
    where
        'tx: 's,
    {
        async move {
            let Some(mark) = usage_resume_mark(run) else {
                return Ok(());
            };
            let sid = run["session_id"].as_str().unwrap_or("");
            let Some(mut session) =
                crate::send_future(self.records.session_record_in(tx, sid)).await?
            else {
                return Ok(());
            };
            if session["usage_resume_mark"] == mark {
                return Ok(());
            }
            session["usage_resumes"] = json!(session["usage_resumes"].as_u64().unwrap_or(0) + 1);
            session["usage_resume_mark"] = json!(mark);
            crate::send_future(
                sqlx::query("UPDATE docs SET value=? WHERE key=?")
                    .bind(self.records.encode_user_record(&session)?)
                    .bind(format!("session:{sid}"))
                    .execute(&mut **tx),
            )
            .await?;
            Ok(())
        }
    }

    /// The account's unfinished run views whose status is one of `statuses`, oldest admission
    /// first, with no window: runs in other statuses (old stopped or paused runs) cannot push
    /// these out. A parked run is indexed `parked` whatever its status other than queued,
    /// running or finished (`index_status`), so `parked` rows are read too whenever such a
    /// status is asked for, and every view is kept only when its own status is in `statuses`.
    /// Statuses are bound parameters; only the `?` count is formatted.
    pub async fn runs_with_status(&self, statuses: &[&str]) -> Result<Vec<Value>> {
        self.views_with_status(None, statuses).await
    }

    /// [`Self::runs_with_status`] for session `sid` only, through the `runs_session` index.
    pub async fn session_runs_with_status(
        &self,
        sid: &str,
        statuses: &[&str],
    ) -> Result<Vec<Value>> {
        self.views_with_status(Some(sid), statuses).await
    }

    async fn views_with_status(&self, sid: Option<&str>, statuses: &[&str]) -> Result<Vec<Value>> {
        let mut wanted: Vec<&str> = statuses.to_vec();
        if wanted.iter().any(|s| {
            !matches!(
                *s,
                "queued" | "running" | "completed" | "cancelled" | "failed"
            )
        }) {
            wanted.push("parked");
        }
        if statuses.is_empty() {
            return Ok(Vec::new());
        }
        let marks = vec!["?"; wanted.len()].join(",");
        let sql = format!(
            "SELECT d.value FROM run_index r JOIN docs d ON d.key='run_view:'||r.id \
             WHERE {session}r.status IN ({marks}) ORDER BY COALESCE(r.enqueue_seq,r.rowid)",
            session = if sid.is_some() {
                "r.session_id=? AND "
            } else {
                ""
            }
        );
        let mut query = sqlx::query(&sql);
        if let Some(sid) = sid {
            query = query.bind(sid);
        }
        for status in &wanted {
            query = query.bind(*status);
        }
        let rows = query.fetch_all(self.pool).await?;
        let mut views = Vec::with_capacity(rows.len());
        for row in &rows {
            let view = self.records.unseal(&row.get::<Vec<u8>, _>("value"))?;
            if statuses.contains(&view["status"].as_str().unwrap_or("failed")) {
                views.push(view);
            }
        }
        Ok(views)
    }

    /// Whether run `id` exists and is unfinished, from the plain index (no decrypt).
    pub async fn run_unfinished(&self, id: &str) -> Result<bool> {
        let unfinished: i64 = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM run_index WHERE id=? AND status NOT IN ('completed','cancelled','failed'))")
            .bind(id)
            .fetch_one(self.pool)
            .await?;
        Ok(unfinished != 0)
    }

    /// How many of the account's runs are live ([`LIVE_STATUSES`]): a plain count of the
    /// index rows in those statuses, plus the `parked` rows whose view status is live (only
    /// those few views are decrypted).
    pub async fn live_run_count(&self) -> Result<usize> {
        let marks = vec!["?"; LIVE_STATUSES.len()].join(",");
        let sql = format!("SELECT COUNT(*) FROM run_index WHERE status IN ({marks})");
        let mut query = sqlx::query_scalar::<_, i64>(&sql);
        for status in LIVE_STATUSES {
            query = query.bind(status);
        }
        let plain = usize::try_from(query.fetch_one(self.pool).await?)?;
        let rows = sqlx::query("SELECT d.value FROM run_index r JOIN docs d ON d.key='run_view:'||r.id WHERE r.status='parked'")
            .fetch_all(self.pool)
            .await?;
        let mut parked = 0;
        for row in &rows {
            let view = self.records.unseal(&row.get::<Vec<u8>, _>("value"))?;
            if LIVE_STATUSES.contains(&view["status"].as_str().unwrap_or("failed")) {
                parked += 1;
            }
        }
        Ok(plain + parked)
    }

    /// The account's unfinished run views, oldest admission first, at most 200. Callers
    /// that only care about one conversation use [`Self::active_runs_for`], which neither
    /// decrypts other conversations' runs nor misses one past this window.
    pub async fn active_runs(&self) -> Result<Vec<Value>> {
        let rows=sqlx::query("SELECT d.value FROM run_index r JOIN docs d ON d.key='run_view:'||r.id WHERE r.status NOT IN ('completed','cancelled','failed') ORDER BY COALESCE(r.enqueue_seq,r.rowid) LIMIT 200")
            .fetch_all(self.pool).await?;
        rows.iter()
            .map(|r| self.records.unseal(&r.get::<Vec<u8>, _>("value")))
            .collect()
    }

    /// Session `sid`'s unfinished run views, in the same admission order as
    /// [`Self::active_runs`]. Read through the `runs_session` index, so other conversations'
    /// runs are neither decrypted nor able to push this one's out of a window.
    pub async fn active_runs_for(&self, sid: &str) -> Result<Vec<Value>> {
        let rows=sqlx::query("SELECT d.value FROM run_index r JOIN docs d ON d.key='run_view:'||r.id WHERE r.session_id=? AND r.status NOT IN ('completed','cancelled','failed') ORDER BY COALESCE(r.enqueue_seq,r.rowid) LIMIT 200")
            .bind(sid)
            .fetch_all(self.pool).await?;
        rows.iter()
            .map(|r| self.records.unseal(&r.get::<Vec<u8>, _>("value")))
            .collect()
    }

    /// The runs the scheduler acts on, by admission order, from the plain run index only (no
    /// window, no decrypt): `queued` runs to claim, `waiting_approval` and `parked` runs whose
    /// expiry or auto approval it checks (both reported as `waiting_approval`), and `paused`
    /// runs it offers to component restore. `(id, status)` pairs.
    pub async fn scheduler_runs(&self) -> Result<Vec<(String, String)>> {
        let rows: Vec<(String, String)> = sqlx::query_as(concat!("SELECT id,status FROM run_index WHERE status NOT IN ('completed','cancelled','failed') AND status IN ", scheduler_statuses!(), " ORDER BY COALESCE(enqueue_seq,rowid)"))
            .fetch_all(self.pool)
            .await?;
        Ok(rows
            .into_iter()
            .map(|(id, status)| {
                let status = if status == "parked" {
                    "waiting_approval".to_owned()
                } else {
                    status
                };
                (id, status)
            })
            .collect())
    }

    /// Whether the scheduler has anything to do in this account now, from plain columns only
    /// (no decrypt): a run in [`Self::scheduler_runs`] (queued, waiting for approval, parked or
    /// paused) or an unacknowledged loop command. Read on every pass; it only decides whether
    /// the pass takes the loop gate for this account, never what is done.
    pub async fn scheduler_has_work(&self) -> Result<bool> {
        Ok(sqlx::query_scalar(concat!(
            "SELECT EXISTS(SELECT 1 FROM run_index WHERE status IN ",
            scheduler_statuses!(),
            ") OR EXISTS(SELECT 1 FROM loop_commands WHERE acknowledged_at IS NULL)"
        ))
        .fetch_one(self.pool)
        .await?)
    }

    /// What message admission needs, counted from the index (decrypting only parked runs'
    /// views): how many of the account's runs are live ([`LIVE_STATUSES`]; old stopped, paused or recovery runs do not count),
    /// and whether `sid` has an unfinished run at all (as [`Self::active_runs_for`] would find
    /// it). The index and the view are written together, with the same session and the same
    /// finished-or-not status.
    pub async fn admission_counts(&self, sid: &str) -> Result<(usize, bool)> {
        let count = self.live_run_count().await?;
        let session: i64 = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM run_index r JOIN docs d ON d.key='run_view:'||r.id WHERE r.session_id=? AND r.status NOT IN ('completed','cancelled','failed'))")
            .bind(sid)
            .fetch_one(self.pool)
            .await?;
        Ok((count, session != 0))
    }

    // doc: message-policy#after-stop
    /// Show the text a model call stopped by the user had written (streamed before the Stop,
    /// or a bridge harness's reply sent after its client interrupted it) as its own chat bubble
    /// labelled "Completed after the stop request", or "after the undo request" when an Undo
    /// already removed the run's history. It is written to `chat` only: model context is built
    /// from `interactions`, so the model never sees it.
    pub async fn after_stop(&self, run: &Value, text: &str) -> Result<()> {
        let text = text.trim();
        let (Some(sid), Some(rid)) = (run["session_id"].as_str(), run["id"].as_str()) else {
            return Ok(());
        };
        if text.is_empty() {
            return Ok(());
        }
        let after = if run["history_removed"] == true {
            "undo"
        } else {
            "stop"
        };
        let mut tx = self.pool.begin().await?;
        let shown: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM chat WHERE id LIKE ?")
            .bind(format!("after_stop:{rid}:%"))
            .fetch_one(&mut *tx)
            .await?;
        let id = format!("after_stop:{rid}:{}", shown + 1);
        sqlx::query("INSERT INTO chat(id,session_id,run_id,role,content,created_at) VALUES(?,?,?,'assistant',?,strftime('%s','now'))")
            .bind(&id)
            .bind(sid)
            .bind(rid)
            .bind(self.records.encode_user_record(&json!(text))?)
            .execute(&mut *tx)
            .await?;
        sqlx::query("INSERT INTO docs(key,value) VALUES(?,?) ON CONFLICT(key) DO UPDATE SET value=excluded.value")
            .bind(format!("message_meta:{id}"))
            .bind(self.records.encode_user_record(&json!({"message_kind":"after_stop","after":after}))?)
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        Ok(())
    }

    pub async fn recent_runs(&self, sid: Option<&str>) -> Result<Vec<Value>> {
        let rows = if let Some(sid) = sid {
            sqlx::query("SELECT d.value FROM run_index r JOIN docs d ON d.key='run_view:'||r.id WHERE r.session_id=? ORDER BY r.updated_at DESC LIMIT 100").bind(sid).fetch_all(self.pool).await?
        } else {
            sqlx::query("SELECT d.value FROM run_index r JOIN docs d ON d.key='run_view:'||r.id WHERE r.status='failed' ORDER BY r.updated_at DESC LIMIT 50").fetch_all(self.pool).await?
        };
        rows.iter()
            .map(|r| self.records.unseal(&r.get::<Vec<u8>, _>("value")))
            .collect()
    }

    /// The views of the account's newest `limit` completed runs, newest first (the
    /// `runs_status` index), for start-up recovery of a status left pending.
    pub async fn recent_completed_runs(&self, limit: i64) -> Result<Vec<Value>> {
        let rows = sqlx::query("SELECT d.value FROM run_index r JOIN docs d ON d.key='run_view:'||r.id WHERE r.status='completed' ORDER BY r.updated_at DESC LIMIT ?")
            .bind(limit)
            .fetch_all(self.pool)
            .await?;
        rows.iter()
            .map(|r| self.records.unseal(&r.get::<Vec<u8>, _>("value")))
            .collect()
    }

    /// The run's `run_revision` from its small run view (no full run read); `None` when the
    /// view is missing or carries none. Every run save rewrites the view with a raised revision.
    pub async fn run_view_revision(&self, id: &str) -> Result<Option<u64>> {
        let raw: Option<Vec<u8>> = sqlx::query_scalar("SELECT value FROM docs WHERE key=?")
            .bind(format!("run_view:{id}"))
            .fetch_optional(self.pool)
            .await?;
        Ok(raw
            .map(|raw| self.records.unseal(&raw))
            .transpose()?
            .and_then(|view| view["run_revision"].as_u64()))
    }

    /// The session's newest run view, or `None` (the single run the chat controls show).
    pub async fn newest_run_view(&self, sid: &str) -> Result<Option<Value>> {
        let raw: Option<Vec<u8>> = sqlx::query_scalar("SELECT d.value FROM run_index r JOIN docs d ON d.key='run_view:'||r.id WHERE r.session_id=? ORDER BY r.updated_at DESC LIMIT 1")
            .bind(sid)
            .fetch_optional(self.pool)
            .await?;
        raw.map(|raw| self.records.unseal(&raw)).transpose()
    }

    /// The database copy's change value and clock (`webagent_storage::revisions::run_clock`),
    /// read before a full run read so that run's cursor never runs ahead of what it sent.
    pub async fn run_clock(&self) -> Result<Option<(String, i64)>> {
        let mut conn = self.pool.acquire().await?;
        Ok(webagent_storage::revisions::run_clock(&mut conn).await)
    }

    /// What changed among session `sid`'s newest 100 runs since `after` (a clock this
    /// database gave out): the window's ids in [`Self::recent_runs`] order, and the views of
    /// only the runs written since, decrypted in the same read transaction as the window.
    /// `None` when the change tables are missing.
    pub async fn changed_runs(&self, sid: &str, after: i64) -> Result<Option<ChangedRuns>> {
        let mut tx = self.pool.begin().await?;
        let Some(window) = webagent_storage::revisions::run_window(&mut tx, sid, 100).await else {
            return Ok(None);
        };
        let mut views = Vec::new();
        for (id, seq) in &window.rows {
            if seq.is_some_and(|seq| seq > after) {
                let raw: Option<Vec<u8>> = sqlx::query_scalar("SELECT value FROM docs WHERE key=?")
                    .bind(format!("run_view:{id}"))
                    .fetch_optional(&mut *tx)
                    .await?;
                if let Some(raw) = raw {
                    views.push(self.records.unseal(&raw)?);
                }
            }
        }
        tx.commit().await?;
        Ok(Some(ChangedRuns {
            instance: window.instance,
            clock: window.clock,
            window: window.rows.into_iter().map(|(id, _)| id).collect(),
            views,
        }))
    }

    /// When this session's other runs last changed (Unix seconds); after a restart this
    /// stands in for the forgotten time of the session's last model call.
    /// The session's newest run, by admission order.
    pub async fn newest_run_id(&self, sid: &str) -> Result<Option<String>> {
        Ok(sqlx::query_scalar(
            "SELECT id FROM run_index WHERE session_id=? ORDER BY COALESCE(enqueue_seq,rowid) DESC LIMIT 1",
        )
        .bind(sid)
        .fetch_optional(self.pool)
        .await?)
    }

    pub async fn last_other_run_at(&self, sid: &str, rid: &str) -> Result<Option<i64>> {
        Ok(
            sqlx::query_scalar(
                "SELECT MAX(updated_at) FROM run_index WHERE session_id=? AND id<>?",
            )
            .bind(sid)
            .bind(rid)
            .fetch_one(self.pool)
            .await?,
        )
    }

    /// Stored run views with a run-health record, newest first and at most `limit`, updated
    /// at or after `since` (Unix seconds). With `session`, only that session's conversation
    /// tree: its spawn root and every session spawned under that root.
    pub async fn health_views(
        &self,
        session: Option<&str>,
        since: i64,
        limit: i64,
    ) -> Result<Vec<Value>> {
        let rows = match session {
            Some(sid) => {
                let tree = self.session_tree(sid).await?;
                let tree = serde_json::to_string(&tree)?;
                sqlx::query("SELECT d.value FROM run_index r JOIN docs d ON d.key='run_view:'||r.id WHERE r.session_id IN (SELECT value FROM json_each(?)) AND r.updated_at>=? ORDER BY r.updated_at DESC LIMIT ?")
                    .bind(tree).bind(since).bind(limit).fetch_all(self.pool).await?
            }
            None => sqlx::query("SELECT d.value FROM run_index r JOIN docs d ON d.key='run_view:'||r.id WHERE r.updated_at>=? ORDER BY r.updated_at DESC LIMIT ?")
                .bind(since).bind(limit).fetch_all(self.pool).await?,
        };
        rows.iter()
            .map(|r| self.records.unseal(&r.get::<Vec<u8>, _>("value")))
            .filter(|view| !matches!(view, Ok(v) if !v["run_health"].is_object()))
            .collect()
    }

    /// `sid`'s conversation tree from the spawn records (`core_spawn_origin:{sid}`): the root
    /// and every session whose recorded root it is.
    async fn session_tree(&self, sid: &str) -> Result<Vec<String>> {
        let mut tx = self.pool.begin().await?;
        let rows: Vec<(String, Vec<u8>)> = sqlx::query_as(
            "SELECT key,value FROM docs WHERE key>='core_spawn_origin:' AND key<'core_spawn_origin;'",
        )
        .fetch_all(&mut *tx)
        .await?;
        let mut origins = Vec::with_capacity(rows.len());
        for (key, raw) in rows {
            let origin = self.records.decode_document(&mut tx, &raw).await?;
            let child = key.trim_start_matches("core_spawn_origin:").to_owned();
            origins.push((child, origin["root_session_id"].as_str().map(str::to_owned)));
        }
        tx.commit().await?;
        let root = origins
            .iter()
            .find(|(child, _)| child == sid)
            .and_then(|(_, root)| root.clone())
            .unwrap_or_else(|| sid.to_owned());
        let mut tree = vec![root.clone()];
        tree.extend(
            origins
                .into_iter()
                .filter(|(child, origin)| {
                    origin.as_deref() == Some(root.as_str()) && *child != root
                })
                .map(|(child, _)| child),
        );
        Ok(tree)
    }

    pub async fn save_run(&self, run: &mut Value, kind: &str, payload: &Value) -> Result<()> {
        self.prepare_context_assets_operation(run).await?;
        self.save_run_inner(run, kind, payload, false, false)
            .await
            .map(|_| ())
    }

    /// [`Self::save_run`], returning the run counter the save's transaction read right after
    /// its write (RUN-SAVE A4), but only when the caller's `run`, as the save leaves it, is
    /// equal to the document committed at that counter (compared once, after the save, with
    /// the value it keeps) and the run is not finished. `None` in every other case: nothing
    /// was written, the counter was unreadable, the run finished, or the two differ.
    pub async fn save_run_counted(
        &self,
        run: &mut Value,
        kind: &str,
        payload: &Value,
    ) -> Result<Option<i64>> {
        self.prepare_context_assets_operation(run).await?;
        self.save_run_inner(run, kind, payload, false, true).await
    }

    pub async fn save_run_override(
        &self,
        run: &mut Value,
        kind: &str,
        payload: &Value,
    ) -> Result<()> {
        if matches!(
            run["status"].as_str(),
            Some("cancelled" | "stopped" | "failed" | "recovery")
        ) {
            // Stop/revocation must not wait for an unavailable pure planner.
            // Work on a clone so a rejected run fence retains caller staging for inspection.
            let mut closing = run.clone();
            closing
                .as_object_mut()
                .ok_or_else(|| anyhow!("Invalid run document"))?
                .remove("_context_assets_operation");
            closing
                .as_object_mut()
                .unwrap()
                .remove("_context_assets_write");
            self.save_run_inner(&mut closing, kind, payload, true, false)
                .await?;
            *run = closing;
            return Ok(());
        }
        self.prepare_context_assets_operation(run).await?;
        self.save_run_inner(run, kind, payload, true, false)
            .await
            .map(|_| ())
    }

    fn save_run_inner<'s>(
        &'s self,
        run: &'s mut Value,
        kind: &'s str,
        payload: &'s Value,
        allow_expired: bool,
        counted: bool,
    ) -> impl std::future::Future<Output = Result<Option<i64>>> + Send + 's {
        webagent_boundary::future(async move {
            // LONG-CHATS stage 0: the whole save, every exit included.
            let _timed = RunTimer::start(RunTime::Save);
            crate::runtime::outside::settle(run);
            let rid = run["id"]
                .as_str()
                .ok_or_else(|| anyhow!("Run has no id"))?
                .to_owned();
            // Auto-plus (`runtime::auto_plus`): the record changes this save carries leave the
            // run first, so no fence below compares them and the run never stores them.
            let mut auto_plus = crate::runtime::auto_plus::take_staged(run);
            if kind == "model_output" {
                count_model_calls(run, payload);
                crate::runtime::auto_plus::note_call(run, &mut auto_plus);
            }
            let _context_guard = if reshapes_context(kind) {
                Some(crate::send_future(self.records.context_gate().write()).await)
            } else {
                None
            };
            let mut tx = self.pool.begin().await?;
            // HELD-WRITE: diagnostics only (off by default; see runtime::held_write).
            let held = crate::runtime::held_write::start("save_run");
            sqlx::query("UPDATE docs SET key=key WHERE key=?")
                .bind(format!("run:{rid}"))
                .execute(&mut *tx)
                .await?;
            crate::send_future(
                self.chat.require_active_session(
                    &mut tx,
                    run["session_id"]
                        .as_str()
                        .ok_or_else(|| anyhow!("Run has no session"))?,
                ),
            )
            .await?;
            if !matches!(kind, "run_status")
                || !matches!(
                    run["status"].as_str(),
                    Some("cancelled" | "stopped" | "recovery" | "failed")
                )
            {
                crate::send_future(self.chat.require_chat(&mut tx, run)).await?;
            }
            let expected = run["run_revision"].as_u64().unwrap_or(0);
            let mut diagnostic_only = false;
            // The first save that ends the run adds its tool use to the owner's counters.
            let mut ending = matches!(
                run["status"].as_str(),
                Some("completed" | "cancelled" | "failed")
            );
            // RUN-STEP-RECORDS T6: the stored metadata's split-input reference, read here under
            // the run's writer lock, is handed to the write below instead of read again.
            let mut prior_input = None;
            // Statement reduction S2: the run's write counter comes with the metadata, in the
            // same statement under the writer lock (N2 uses it to skip re-reading the rows), and
            // whether the stored run can carry a failure notice (T7 skips a needless DELETE).
            let mut prior_counter = None;
            let mut notice_possible = true;
            let stored = sqlx::query_as::<_, (Vec<u8>, Option<i64>)>(
                "SELECT value,(SELECT record FROM run_revisions WHERE run_id=?) FROM docs WHERE key=?",
            )
            .bind(&rid)
            .bind(format!("run:{rid}"))
            .fetch_optional(&mut *tx)
            .await?;
            if let Some((raw, counter)) = stored {
                prior_counter = counter;
                // RECOVERY-FENCE-METADATA: active transitions compare only durable
                // metadata. Do not hydrate history merely to validate ownership.
                // Terminal idempotency compares the whole document, so retain the
                // corruption-checking reconstruction on that path. write_document
                // still verifies retained items before committing any input delta.
                let unsealing = RunTimer::start(RunTime::MetadataUnseal);
                let metadata = self.records.unseal(&raw)?;
                drop(unsealing);
                prior_input = metadata.get("_recovery_input").cloned();
                notice_possible = notice_shown(&metadata);
                if metadata["history_removed"] == true {
                    return Err(anyhow!("Run removed by Undo"));
                }
                let previous = if matches!(
                    metadata["status"].as_str(),
                    Some("completed" | "cancelled" | "failed")
                ) {
                    crate::send_future(self.records.decode_document(&mut tx, &raw)).await?
                } else {
                    metadata
                };
                // A late tool error may add validated evidence only. The worker that reports it
                // may still hold the input the finished run no longer stores, so that copy is
                // set aside when comparing; such a save never adds to the history below.
                if matches!(
                    previous["status"].as_str(),
                    Some("completed" | "cancelled" | "failed")
                ) {
                    ending = false;
                }
                diagnostic_only = kind == "run_status"
                    && crate::tools::failure::diagnostic_only_update(
                        &finished_record(&previous),
                        &finished_record(run),
                    );
                // A completed run's status (flag and note) may arrive after publication, once.
                let closing_only = kind == "closing_status" && closing_only_update(&previous, run);
                if previous["generation"] != run["generation"]
                    || previous["lease_epoch"] != run["lease_epoch"]
                    || previous["run_revision"].as_u64().unwrap_or(0) != expected
                    || (matches!(previous["status"].as_str(),Some("completed"|"cancelled"|"failed"))
                    && previous!=*run
                    // Terminal state/results stay immutable and every existing fence still applies.
                    && !diagnostic_only
                    && !closing_only)
                    || (previous["status"] != "running"
                        && run["status"] == "running"
                        && previous["lease_epoch"].as_i64().unwrap_or(0) > 0)
                {
                    return Err(anyhow!("Run fence rejected stale transition"));
                }
                if previous == *run && run["status"] == "completed" {
                    return Ok(None);
                }
                // RUN LIMITS: time a run spent waiting for a person does not use its clock.
                crate::workflow::skip_person_wait(run, &previous, crate::now());
                if !allow_expired
                    && previous["status"] == "running"
                    && previous["lease_epoch"].as_i64().unwrap_or(0) > 0
                {
                    let lease = sqlx::query(
                        "SELECT lease_epoch,lease_owner,lease_expires_at FROM run_index WHERE id=?",
                    )
                    .bind(&rid)
                    .fetch_one(&mut *tx)
                    .await?;
                    let until: i64 = lease.get("lease_expires_at");
                    let lease_epoch: i64 = lease.get("lease_epoch");
                    let lease_owner: Option<String> = lease.get("lease_owner");
                    let now = std::time::SystemTime::now()
                        .duration_since(std::time::UNIX_EPOCH)?
                        .as_secs() as i64;
                    if until < now
                        || lease_epoch != run["lease_epoch"].as_i64().unwrap_or(0)
                        || lease_owner.as_deref() != run["lease_owner"].as_str()
                    {
                        return Err(anyhow!("Run lease expired or changed"));
                    }
                }
            } else if expected != 0 {
                return Err(anyhow!("Run revision missing"));
            }
            // A parked run ends beside the conversation's own run and its waiting messages.
            if run["status"] == "completed" && run["parked"] != true && kind != "closing_status" {
                crate::send_future(
                    self.chat.followup_publication_guard(
                        &mut tx,
                        run["session_id"].as_str().unwrap_or(""),
                    ),
                )
                .await?;
            }
            // Stage computation happened before writer admission. Ledger CAS and the
            // successful result checkpoint now share every existing run ownership fence.
            crate::send_future(self.apply_context_assets_write(&mut tx, run)).await?;
            // The chat's Auto-plus record, likewise after every fence: it commits with the run.
            crate::send_future(crate::runtime::auto_plus::apply_in(
                self.records,
                &mut tx,
                run["session_id"].as_str().unwrap_or_default(),
                &auto_plus,
            ))
            .await;
            if reshapes_context(kind) {
                crate::send_future(
                    self.reset_context_asset_layouts(&mut tx, run["session_id"].as_str().unwrap()),
                )
                .await?;
            }
            let mut persisted = finished_record(run);
            if let Some(revision) = run["_context_assets_write"]["state"]["revision"].as_u64() {
                persisted["context_assets_revision"] = json!(revision);
            }
            persisted
                .as_object_mut()
                .unwrap()
                .remove("_context_assets_write");
            persisted
                .as_object_mut()
                .unwrap()
                .remove("_context_assets_operation");
            persisted.as_object_mut().unwrap().remove("_activity_items");
            if let Some(id) = run["input"]
                .as_array()
                .and_then(|items| items.last())
                .filter(|item| item["type"] == "function_call_output")
                .and_then(|item| item["call_id"].as_str())
            {
                if let Some(map) = persisted["_tool_execution_metadata"].as_object_mut() {
                    map.remove(id);
                }
            }
            persisted["run_revision"] = json!(expected + 1);
            // RUN-STEP-RECORDS T5: the active-session and chat checks above ran in
            // this transaction before any write and cover every case `write_document` checks
            // (it checks non-finished runs; the chat unless stopped or recovery), so the
            // run write does not read the session twice more. T3: it returns the stored run
            // with the counter read right after the write, kept below once COMMIT succeeds.
            let run_key = format!("run:{rid}");
            let saved = crate::send_future(self.records.write_run_document(
                &mut tx,
                &run_key,
                &persisted,
                prior_input.as_ref(),
                prior_counter,
            ))
            .await?;
            // Large model and tool outputs live in interactions and the run checkpoint.
            if kind != "model_output" && kind != "tool_result" {
                let event_payload = if kind == "context_compacted" {
                    json!({"run_id":rid,"segment_id":payload["segment_id"],
                    "source_digest":payload["source_digest"],
                    "dropped_items":payload["dropped_items"]})
                } else {
                    payload.clone()
                };
                // A progress update names its run so the log keeps only the newest per run.
                sqlx::query("INSERT INTO events(session_id,kind,payload,run_id) VALUES(?,?,?,?)")
                    .bind(run["session_id"].as_str().unwrap())
                    .bind(kind)
                    .bind(self.records.encode_user_record(&event_payload)?)
                    .bind((kind == "run_status").then_some(rid.as_str()))
                    .execute(&mut *tx)
                    .await?;
            }
            let sid = run["session_id"]
                .as_str()
                .ok_or_else(|| anyhow!("Run has no session"))?;
            let rid = run["id"].as_str().ok_or_else(|| anyhow!("Run has no id"))?;
            // A model output's own tool results answer calls saved below, so they are
            // saved after those calls.
            // History entries the server adds end the input with their own result; they are
            // saved below, call first, so the latest-result save is skipped for them.
            if kind != "model_output"
                && kind != "history_rows"
                && kind != "closing_status"
                && !diagnostic_only
            {
                crate::send_future(self.insert_tool_output(&mut tx, run, sid, rid)).await?;
            }
            if kind == "working_message" && run["module_silent"] != true {
                // The private control result and public bubble commit together.
                let message_id = payload["id"]
                    .as_str()
                    .ok_or_else(|| anyhow!("Working message has no ID"))?;
                let text = payload["text"]
                    .as_str()
                    .ok_or_else(|| anyhow!("Working message has no text"))?;
                if payload["replaces_live"] == true {
                    // An agent-chosen publication takes the open live message's place.
                    crate::send_future(self.chat.drop_live_message(&mut tx, sid, rid)).await?;
                }
                crate::send_future(
                    self.chat
                        .insert_working_message(&mut tx, sid, rid, message_id, text),
                )
                .await?;
            }
            // Main Notes updates and mode changes join the session's history like any tool
            // exchange, so later runs rebuild them from the journal until compaction.
            if kind == "history_rows" {
                for (ordinal, item) in payload["items"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .enumerate()
                {
                    let call_id = item["call_id"]
                        .as_str()
                        .ok_or_else(|| anyhow!("History entry has no call ID"))?;
                    // A result uses the latest-result key, so a later save that finds it last in
                    // the input sees it saved already and does not add it again.
                    let step = if item["type"] == "function_call_output" {
                        format!("tool:{call_id}")
                    } else {
                        format!("rows:{call_id}:{ordinal}")
                    };
                    crate::send_future(
                        self.chat.insert_interaction(&mut tx, sid, rid, &step, item),
                    )
                    .await?;
                }
            }
            if kind == "model_output" {
                let output = payload["output"]
                    .as_array()
                    .ok_or_else(|| anyhow!("Model output is missing"))?;
                // Not `turns`: a resume resets it, and a repeated step key is silently ignored.
                let turn = crate::runtime::run::model_turn(run);
                for (ordinal, item) in output.iter().enumerate() {
                    crate::send_future(self.chat.insert_interaction(
                        &mut tx,
                        sid,
                        rid,
                        &format!("model:{turn}:{ordinal}"),
                        item,
                    ))
                    .await?;
                    let text = item["content"]
                        .as_array()
                        .map(|parts| {
                            parts
                                .iter()
                                .filter_map(|part| part["text"].as_str())
                                .collect::<Vec<_>>()
                                .join("")
                        })
                        .unwrap_or_default();
                    if run["module_silent"] != true
                        && payload["auto_promote"] != true
                        && run["promotion_mode"] != "auto"
                        && run["status"] == "running"
                        && item["type"] == "message"
                        && !text.trim().is_empty()
                        && text.len() <= 16384
                    {
                        // LIVE-SLOT: the run's newest unpublished message replaces its open live
                        // message, so a run always shows its latest word. A published message,
                        // a terminal reply or a later user message closes the slot.
                        crate::send_future(self.chat.replace_live_message(
                            &mut tx,
                            sid,
                            rid,
                            &format!("live:{rid}:{turn}:{ordinal}"),
                            &text,
                        ))
                        .await?;
                    }
                    if run["module_silent"] != true
                        && payload["auto_promote"] == true
                        && item["type"] == "message"
                    {
                        if run["status"] == "completed" {
                            return Err(anyhow!("Final reply cannot be auto promoted"));
                        }
                        if !text.trim().is_empty() {
                            let message_id = format!("working:{rid}:auto:{turn}:{ordinal}");
                            // The interaction and its public bubble share this transaction.
                            crate::send_future(self.chat.insert_working_message(
                                &mut tx,
                                sid,
                                rid,
                                &message_id,
                                &text,
                            ))
                            .await?;
                        }
                    }
                }
                // A chat panel ends the agent's turn, so the newest live message, however
                // many tool calls came between, is its closing word: publish it. A reply the
                // turn-end task check answered with a nudge stays shown the same way.
                let closing = payload["keep_live"] == true
                    || output.iter().any(|item| {
                        item["type"] == "function_call" && item["name"] == "ask_user_form"
                    });
                if closing && run["module_silent"] != true {
                    crate::send_future(self.chat.keep_live_message(&mut tx, sid, rid)).await?;
                }
                // Before the terminal reply, whose context boundary must include it.
                crate::send_future(self.insert_tool_output(&mut tx, run, sid, rid)).await?;
                if run["status"] == "completed" {
                    let text = payload["terminal_text"]
                        .as_str()
                        .ok_or_else(|| anyhow!("Terminal reply is missing"))?;
                    if text.trim().is_empty() {
                        return Err(anyhow!("Terminal reply is empty"));
                    }
                    if run["module_silent"] != true {
                        crate::send_future(self.chat.drop_live_message(&mut tx, sid, rid)).await?;
                        crate::send_future(self.chat.insert_chat(
                            &mut tx,
                            sid,
                            rid,
                            "assistant",
                            &json!(text),
                        ))
                        .await?;
                    }
                    // Naming is queued with terminal publication, never a detached
                    // after-commit hook that could be lost during restart.
                    if run["module_silent"] != true {
                        crate::send_future(self.chat.queue_session_naming(&mut tx, sid, run))
                            .await?;
                    }
                }
            }
            if ending {
                crate::send_future(self.count_tool_use(&mut tx, run)).await?;
            }
            // Activity-only rows (compaction call/result, scheduled retries, retired preloads, closing
            // reminders, model-call usage, saved approvals); context assembly skips their steps.
            for entry in run["_activity_items"].as_array().into_iter().flatten() {
                let step = entry["step"]
                    .as_str()
                    .filter(|step| {
                        [
                            "compaction:",
                            "retry:",
                            "preload:",
                            "closing:",
                            "usage:",
                            "approval:",
                        ]
                        .iter()
                        .any(|prefix| step.starts_with(prefix))
                    })
                    .ok_or_else(|| anyhow!("Activity row has an invalid step"))?;
                crate::send_future(self.chat.insert_interaction(
                    &mut tx,
                    sid,
                    rid,
                    step,
                    &entry["item"],
                ))
                .await?;
            }
            crate::send_future(self.background_claim_delivery(&mut tx, run)).await?;
            // Somebody who joined works with their own copy of the public messages, kept in their
            // run: their saves never replace the owner's saved context.
            let owners = run["requester_user_id"]
                .as_str()
                .is_none_or(|person| person == self.records.current_user_id());
            if kind == "context_reordered" && owners {
                // A reorder summarizes nothing, so there is no recall segment: it saves the
                // reordered history as the checkpoint and rebuilds the Main Notes snapshot.
                let session_key = format!("session:{sid}");
                let row = sqlx::query("SELECT value FROM docs WHERE key=?")
                    .bind(&session_key)
                    .fetch_one(&mut *tx)
                    .await?;
                let mut session = self.records.unseal(&row.get::<Vec<u8>, _>("value"))?;
                let through = sqlx::query_scalar::<_, i64>(
                    "SELECT COALESCE(MAX(seq),0) FROM interactions WHERE session_id=?",
                )
                .bind(sid)
                .fetch_one(&mut *tx)
                .await?;
                // The history goes to its own record (`webagent_storage::checkpoint`), so the
                // session record every check reads keeps only the cursor.
                session["checkpoint_through"] = json!(through);
                if let Some(fields) = session.as_object_mut() {
                    fields.remove("checkpoint_input");
                }
                sqlx::query("INSERT INTO docs(key,value) VALUES(?,?) ON CONFLICT(key) DO UPDATE SET value=excluded.value")
                    .bind(format!("session_checkpoint:{sid}"))
                    .bind(self.records.encode_user_record(&json!({"session_id":sid,
                        "checkpoint_input":run["input"],"checkpoint_through":through}))?)
                    .execute(&mut *tx)
                    .await?;
                session["notes_front"] = json!(session["notes_front"].as_u64().unwrap_or(0) + 1);
                sqlx::query("UPDATE docs SET value=? WHERE key=?")
                    .bind(self.records.encode_user_record(&session)?)
                    .bind(&session_key)
                    .execute(&mut *tx)
                    .await?;
            }
            if kind == "context_compacted" && owners {
                let session_key = format!("session:{sid}");
                let row = sqlx::query("SELECT value FROM docs WHERE key=?")
                    .bind(&session_key)
                    .fetch_one(&mut *tx)
                    .await?;
                let mut session = self.records.unseal(&row.get::<Vec<u8>, _>("value"))?;
                let through = sqlx::query_scalar::<_, i64>(
                    "SELECT COALESCE(MAX(seq),0) FROM interactions WHERE session_id=?",
                )
                .bind(sid)
                .fetch_one(&mut *tx)
                .await?;
                // The history goes to its own record (`webagent_storage::checkpoint`), so the
                // session record every check reads keeps only the cursor.
                session["checkpoint_through"] = json!(through);
                if let Some(fields) = session.as_object_mut() {
                    fields.remove("checkpoint_input");
                }
                sqlx::query("INSERT INTO docs(key,value) VALUES(?,?) ON CONFLICT(key) DO UPDATE SET value=excluded.value")
                    .bind(format!("session_checkpoint:{sid}"))
                    .bind(self.records.encode_user_record(&json!({"session_id":sid,
                        "checkpoint_input":run["input"],"checkpoint_through":through}))?)
                    .execute(&mut *tx)
                    .await?;
                // A merge drops the notes changes kept ahead of its blocks: rebuild the snapshot.
                if payload["merge"] == true {
                    session["notes_front"] =
                        json!(session["notes_front"].as_u64().unwrap_or(0) + 1);
                }
                // The original source and the new checkpoint share this user-plane
                // transaction. A recall segment cannot appear without its summary.
                let source = payload["source"]
                    .as_array()
                    .ok_or_else(|| anyhow!("Compaction source missing"))?;
                let source_bytes = serde_json::to_vec(source)?;
                let source_digest = payload["source_digest"]
                    .as_str()
                    .ok_or_else(|| anyhow!("Compaction source digest missing"))?;
                let segment_id = payload["segment_id"]
                    .as_str()
                    .ok_or_else(|| anyhow!("Compaction segment identity missing"))?;
                let rejected = compaction_rejection(
                    source,
                    source_bytes.len(),
                    payload["dropped_items"].as_u64().unwrap_or(0) as usize,
                    source_digest,
                    segment_id,
                    &format!("{}-{}", rid, run["compactions"].as_u64().unwrap_or(0)),
                );
                if let Some(reason) = rejected {
                    return Err(anyhow!("Invalid compaction segment provenance: {reason}"));
                }
                let created_at = crate::now();
                // The discarded prefix is kept only in memory. Recall and events
                // persist no reasoning; a durable hash-only job cleans older copies.
                let clean = crate::context_compaction::recall_source(source);
                let clean_digest = crate::digest(&clean);
                let hashes = self.records.reasoning_hashes(source)?;
                let segment_bytes_avoided = source_bytes
                    .len()
                    .saturating_sub(serde_json::to_vec(&clean)?.len());
                let event_bytes_avoided = serde_json::to_vec(payload)?.len().saturating_sub(
                    serde_json::to_vec(&json!({"run_id":rid,"segment_id":segment_id,
                    "source_digest":source_digest,"dropped_items":source.len()}))?
                    .len(),
                );
                let segment = json!({"schema_version":2,"session_id":sid,"segment_id":segment_id,
                "source_digest":clean_digest,"original_source_digest":source_digest,
                "source":clean,"created_at":created_at});
                sqlx::query("INSERT INTO docs(key,value) VALUES(?,?)")
                    .bind(format!("compaction_segment:{sid}:{segment_id}"))
                    .bind(self.records.encode_user_record(&segment)?)
                    .execute(&mut *tx)
                    .await?;
                if !hashes.is_empty() {
                    let job = json!({"session_id":sid,"segment_id":segment_id,
                    "source_digest":source_digest,"hashes":hashes,
                    "dropped_items":source.len(),
                    "segment_bytes_avoided":segment_bytes_avoided,
                    "event_bytes_avoided":event_bytes_avoided});
                    sqlx::query("INSERT INTO reasoning_cleanup(segment_id,session_id,payload) VALUES(?,?,?)")
                    .bind(segment_id).bind(sid).bind(self.records.encode_user_record(&job)?)
                    .execute(&mut *tx).await?;
                }
                let mut entries = session["compaction_segments"]
                    .as_array()
                    .cloned()
                    .unwrap_or_default();
                // Every segment stays listed: recall reads only listed segments, and the
                // recall tool pages this list, so its size never bounds one call.
                entries.push(json!({"segment_id":segment_id,"source_digest":clean_digest,
                "item_count":clean.len(),"created_at":created_at}));
                session["compaction_segments"] = json!(entries);
                sqlx::query("UPDATE docs SET value=? WHERE key=?")
                    .bind(self.records.encode_user_record(&session)?)
                    .bind(&session_key)
                    .execute(&mut *tx)
                    .await?;
            }
            // Projection assignments and session metadata share the canonical run lease/history
            // transaction, never the tool journal. One read and at most one write of the session
            // record serve both (the transaction holds the writer lock throughout).
            let projection = run.get("tool_result_projection");
            let context_state = run.get("tool_context_state").filter(|_| owners);
            if projection.is_some() || context_state.is_some() {
                if let Some(mut session) =
                    crate::send_future(self.records.session_record_in(&mut tx, sid)).await?
                {
                    let mut changed = false;
                    // RUN-STEP-RECORDS T4: an equal value is not written again, so the session
                    // counter stays put and kept copies stay current; a newer one is written
                    // and an older one is refused, as before.
                    if let Some(state) = projection {
                        use webagent_context::projection::{
                            next_mark, record, record_key, FIELD, MARK,
                        };
                        // #503: in a record of its own, so the session record does not grow
                        // with the chat's tool outputs. Both are written here, together.
                        if let Some(mark) = next_mark(state, &session) {
                            sqlx::query("INSERT INTO docs(key,value) VALUES(?,?) ON CONFLICT(key) DO UPDATE SET value=excluded.value")
                                .bind(record_key(sid))
                                .bind(self.records.encode_user_record(&record(sid, state, &mark))?)
                                .execute(&mut *tx)
                                .await?;
                            session[MARK] = mark;
                            if let Some(fields) = session.as_object_mut() {
                                fields.remove(FIELD);
                            }
                            changed = true;
                        }
                    }
                    if let Some(state) = context_state {
                        if state["clock"].as_u64().unwrap_or(0)
                            >= session["tool_context_state"]["clock"].as_u64().unwrap_or(0)
                            && session["tool_context_state"] != *state
                        {
                            session["tool_context_state"] = state.clone();
                            changed = true;
                        }
                    }
                    if changed {
                        sqlx::query("UPDATE docs SET value=? WHERE key=?")
                            .bind(self.records.encode_user_record(&session)?)
                            .bind(format!("session:{sid}"))
                            .execute(&mut *tx)
                            .await?;
                    }
                }
            }
            crate::send_future(
                self.notifications
                    .stage_run_notification(&mut tx, &persisted),
            )
            .await?;
            crate::send_future(self.index_run_after(&mut tx, &persisted, notice_possible)).await?;
            sqlx::query("INSERT INTO loop_events(run_id,schema_version,kind,payload,created_at) VALUES(?,1,?,?,strftime('%s','now'))")
            .bind(rid).bind(kind).bind(self.records.encode_user_record(&json!({"schema_version":1,"run_id":rid,
                "generation":run["generation"],"lease_epoch":run["lease_epoch"],
                "status":run["status"],"kind":kind}))?)
            .execute(&mut *tx).await?;
            if run["status"] == "completed" {
                sqlx::query("INSERT OR IGNORE INTO publication_outbox(run_id,schema_version,payload,created_at) VALUES(?,1,?,strftime('%s','now'))")
                .bind(rid).bind(self.records.encode_user_record(&json!({"schema_version":1,"run_id":rid,
                    "generation":run["generation"],"status":"completed",
                    "notification_intent":run["closing"]}))?)
                .execute(&mut *tx).await?;
            }
            tx.commit().await?;
            drop(held);
            let committed_assets_revision = persisted.get("context_assets_revision").cloned();
            let committed_tool_metadata = persisted.get("_tool_execution_metadata").cloned();
            self.records.invalidate(&[
                format!("run:{}", run["id"].as_str().unwrap()),
                format!("session:{}", run["session_id"].as_str().unwrap()),
            ]);
            if reshapes_context(kind) {
                self.records.invalidate_context(sid);
            }
            // Retain staging after any failure; clear only after the complete transaction commits.
            if let Some(revision) = committed_assets_revision {
                run["context_assets_revision"] = revision;
            }
            run.as_object_mut().unwrap().remove("_context_assets_write");
            run.as_object_mut()
                .unwrap()
                .remove("_context_assets_operation");
            run.as_object_mut().unwrap().remove("_activity_items");
            if let Some(map) = committed_tool_metadata {
                run["_tool_execution_metadata"] = map;
            }
            run["run_revision"] = json!(expected + 1);
            // The caller's copy now matches what was stored, so its later saves meet the
            // exact terminal fence. RUN-SAVE A2: `finished_record` changes only a finished run;
            // for any other run it is a whole copy of the history that changes nothing.
            if is_finished(run) {
                *run = finished_record(run);
            }
            // T3: only a committed save is kept; the next run read costs one counter statement
            // while no other writer has moved the counter. RUN-SAVE A2: the kept value is
            // `persisted` itself, moved, not a copy of it: the stored document is `persisted` (a
            // finished run is stored as `finished_record` of it, an identity on a record that is
            // already one; applied again here so the kept copy is exactly what is stored).
            // RUN-SAVE A4: a counted save returns its counter only when the caller's copy, now
            // final, equals what was stored (one comparison, no allocation) and the run is not
            // finished; otherwise the step holds nothing and reads the run afresh.
            let mut committed = None;
            if let Some(counter) = saved {
                let kept = if is_finished(&persisted) {
                    finished_record(&persisted)
                } else {
                    persisted
                };
                if counted && !is_finished(&kept) && *run == kept {
                    committed = Some(counter);
                }
                self.records.keep_saved_document(&run_key, counter, kept);
            }
            // The run's usage feed (plus tier 8.6): what it used since its last flush. The save
            // has committed, so a failed flush is logged; the next flush adds the difference.
            if crate::usage_ledger::flushes_when_saved(run) {
                if let Err(error) =
                    crate::send_future(crate::usage_ledger::flush_saved(self.app_pool, run)).await
                {
                    tracing::warn!("Usage feed not flushed: {error}");
                }
            }
            if matches!(
                run["status"].as_str(),
                Some("completed" | "cancelled" | "failed")
            ) {
                // LOOP-WRITER R2: in a loop process the reconcile is queued behind this run's
                // usage records and run by the shared-database writer outside the loop's lock
                // (the save above has committed; a later reconcile only frees the slot later).
                // Elsewhere, or while that writer stops, it runs here as before.
                if crate::send_future(crate::usage_writer::submit(
                    self.app_pool,
                    crate::usage_writer::Record::Reconcile,
                ))
                .await
                .is_err()
                {
                    crate::send_future(self.admission.reconcile_requester_slots()).await?;
                }
            }
            // Evidence after authority: the review log is copied from the committed run
            // and can never fail or stall the save.
            crate::send_future(self.records.review_log(run)).await;
            Ok(committed)
        })
    }

    /// Save the run's newest input item when it is a tool result, with its metadata.
    /// Add one ended run's tool use (`_tool_use`: its model-issued calls, the approvals it asked
    /// for, the saved approvals it used and its repeat-guard events) to the owner's lifetime and
    /// per-day counters (`webagent_storage::tool_use::add_run`). No statement per call or per
    /// model call.
    fn count_tool_use<'s, 'tx>(
        &'s self,
        tx: &'s mut sqlx::Transaction<'tx, sqlx::Sqlite>,
        run: &'s Value,
    ) -> impl std::future::Future<Output = Result<()>> + Send + 's + use<'s, 'tx, R, H, Q, N, U>
    where
        'tx: 's,
    {
        async move {
            let mut counts = tool_use::Counts::new();
            for (name, used) in run["_tool_use"].as_object().into_iter().flatten() {
                let entry = counts.entry(name.clone()).or_default();
                for (slot, field) in entry.iter_mut().zip(TOOL_USE_COUNTERS) {
                    *slot += used[field].as_i64().unwrap_or(0);
                }
            }
            let agent = run["agent_id"].as_str().unwrap_or("shared_default");
            let now = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)?
                .as_secs() as i64;
            tool_use::add_run(&mut **tx, agent, &counts, now).await
        }
    }
    fn insert_tool_output<'s, 'tx>(
        &'s self,
        tx: &'s mut sqlx::Transaction<'tx, sqlx::Sqlite>,
        run: &'s Value,
        sid: &'s str,
        rid: &'s str,
    ) -> impl std::future::Future<Output = Result<()>> + Send + 's + use<'s, 'tx, R, H, Q, N, U>
    where
        'tx: 's,
    {
        async move {
            let items = run["input"]
                .as_array()
                .map(Vec::as_slice)
                .unwrap_or_default();
            // A publish hint (run.rs `append_tool`) follows its result as a user message; the
            // result is still the output to journal, and the hint joins history after it.
            let hint = items
                .last()
                .filter(|item| item["role"] == "user")
                .filter(|_| items.len() >= 2)
                .filter(|_| {
                    run["publish_hint_call"].is_string()
                        && items[items.len() - 2]["call_id"] == run["publish_hint_call"]
                });
            let output = if hint.is_some() {
                items.get(items.len() - 2)
            } else {
                items.last()
            };
            let Some(item) = output.filter(|item| item["type"] == "function_call_output") else {
                return Ok(());
            };
            let call_id = item["call_id"]
                .as_str()
                .ok_or_else(|| anyhow!("Tool output has no call ID"))?;
            let step = format!("tool:{call_id}");
            crate::send_future(self.chat.insert_interaction(tx, sid, rid, &step, item)).await?;
            if let Some(hint) = hint {
                let step = format!("hint:{call_id}");
                crate::send_future(self.chat.insert_interaction(tx, sid, rid, &step, hint)).await?;
            }
            if let Some(metadata) = run["_tool_execution_metadata"].get(call_id) {
                crate::send_future(
                    self.chat
                        .attach_execution_metadata(tx, sid, rid, call_id, metadata),
                )
                .await?;
            }
            Ok(())
        }
    }
    pub fn claim_run<'s>(
        &'s self,
        run: &'s mut Value,
        owner: &'s str,
        generation: &'s str,
    ) -> impl std::future::Future<Output = Result<bool>> + Send + 's {
        self.claim_run_within(run, owner, generation, crate::ports::Capacity::UNBOUNDED)
    }

    /// [`Self::claim_run`] by the loop's scheduler, which passes the server's run ceiling so
    /// admission can count the runs going in every loop, keep the reserved administrator slots
    /// and the per-agent cap.
    pub fn claim_run_within<'s>(
        &'s self,
        run: &'s mut Value,
        owner: &'s str,
        generation: &'s str,
        capacity: crate::ports::Capacity,
    ) -> impl std::future::Future<Output = Result<bool>> + Send + 's {
        async move {
            let rid = run["id"]
                .as_str()
                .ok_or_else(|| anyhow!("Run has no id"))?
                .to_owned();
            let Some(saved) = crate::send_future(self.read_run(&rid)).await? else {
                return Ok(false);
            };
            if saved["status"] != "queued" {
                return Ok(false);
            }
            let mut lifecycle = self.pool.begin().await?;
            crate::send_future(
                self.chat.require_active_session(
                    &mut lifecycle,
                    saved["session_id"]
                        .as_str()
                        .ok_or_else(|| anyhow!("Run session missing"))?,
                ),
            )
            .await?;
            lifecycle.commit().await?;
            if !crate::send_future(
                self.admission
                    .requester_claim_ready(&saved, owner, capacity),
            )
            .await?
            {
                return Ok(false);
            }
            // A yes took one of the server's run places: give it back when the claim fails.
            let claimed =
                crate::send_future(self.claim_admitted(run, rid.clone(), owner, generation)).await;
            if capacity.ceiling != 0 && !matches!(claimed, Ok(true)) {
                if let Err(error) = crate::send_future(self.admission.release_run_place(&rid)).await
                {
                    tracing::warn!(run_id = %rid, %error, "Run place not given back");
                }
            }
            claimed
        }
    }

    /// The claim itself once admission said yes: the run is still queued with the same
    /// generation, lease epoch and revision, and becomes `running` under `owner`'s lease.
    fn claim_admitted<'s>(
        &'s self,
        run: &'s mut Value,
        rid: String,
        owner: &'s str,
        generation: &'s str,
    ) -> impl std::future::Future<Output = Result<bool>> + Send + 's {
        async move {
            // Read-then-write: take the write lock first, so a concurrent writer makes this wait
            // (busy_timeout) instead of failing with 'database is locked'.
            let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
            let held = crate::runtime::held_write::start("claim_run");
            // RUN-SAVE A1: the stored run and its write counter in one statement, under the write
            // lock taken above, so the claim's write below can go through the run-save path: its
            // split-input reference is handed over instead of read again, and the written run is
            // kept after COMMIT (the first step's read is then one counter statement, not a full
            // decode of every history row).
            let run_key = format!("run:{rid}");
            let stored = sqlx::query_as::<_, (Vec<u8>, Option<i64>)>(
                "SELECT value,(SELECT record FROM run_revisions WHERE run_id=?) FROM docs WHERE key=?",
            )
            .bind(&rid)
            .bind(&run_key)
            .fetch_optional(&mut *tx)
            .await?;
            let Some((raw, prior_counter)) = stored else {
                return Ok(false);
            };
            let prior_input = self.records.unseal(&raw)?.get("_recovery_input").cloned();
            let previous = crate::send_future(self.records.decode_document(&mut tx, &raw)).await?;
            // Backoff belongs to the durable claim, so restarts or competing loop
            // processes cannot bypass a queued provider retry's cooldown.
            let now = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)?
                .as_secs();
            if previous["provider_retry_at"]
                .as_u64()
                .is_some_and(|due| due > now)
            {
                return Ok(false);
            }
            crate::send_future(
                self.chat.require_active_session(
                    &mut tx,
                    previous["session_id"]
                        .as_str()
                        .ok_or_else(|| anyhow!("Run session missing"))?,
                ),
            )
            .await?;
            if crate::send_future(self.chat.require_chat(&mut tx, &previous))
                .await
                .is_err()
            {
                return Ok(false);
            }
            if previous["status"] != "queued"
                || previous["generation"] != run["generation"]
                || previous["lease_epoch"] != run["lease_epoch"]
                || previous["run_revision"] != run["run_revision"]
            {
                return Ok(false);
            }
            let epoch: i64 = sqlx::query_scalar("SELECT lease_epoch FROM run_index WHERE id=?")
                .bind(&rid)
                .fetch_one(&mut *tx)
                .await?;
            let mut claimed = run.clone();
            claimed["lease_epoch"] = json!(epoch + 1);
            claimed["lease_owner"] = json!(owner);
            claimed["generation"] = json!(generation);
            claimed["status"] = json!("running");
            claimed["run_revision"] = json!(previous["run_revision"].as_u64().unwrap_or(0) + 1);
            let until = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)?
                .as_secs() as i64
                + Self::RUN_LEASE_SECONDS;
            // RUN-SAVE A1: the active-session and chat checks `write_document` makes for
            // a running run already ran above, in this transaction and before any write (a failed
            // chat check returns before this point). They checked `previous`; they hold
            // for `claimed` only when it names the same session, so
            // the run-save write (which does not check again) is used exactly then. Otherwise the
            // claim writes through `write_document` as before, which checks `claimed` itself.
            let same_checks = claimed["session_id"] == previous["session_id"];
            // LONG-CHATS stage 0: the claim's copy of the run under the loop's lock.
            let claim_write = RunTimer::start(RunTime::ClaimWrite);
            let saved = if same_checks {
                crate::send_future(self.records.write_run_document(
                    &mut tx,
                    &run_key,
                    &claimed,
                    prior_input.as_ref(),
                    prior_counter,
                ))
                .await?
            } else {
                crate::send_future(self.records.write_document(&mut tx, &run_key, &claimed))
                    .await?;
                None
            };
            drop(claim_write);
            self.index_run(&mut tx, &claimed).await?;
            // A direct call of an outside agent tells nobody it started: many come in a row,
            // and the outbox is shared by the whole app.
            if !crate::runtime::outside::call(&claimed) {
                crate::send_future(self.notifications.stage_notification(
                    &mut tx,
                    &format!("started:{rid}"),
                    "run.started",
                    claimed["session_id"].as_str().unwrap(),
                    Some(&rid),
                    Some("running"),
                ))
                .await?;
            }
            sqlx::query(
                "UPDATE run_index SET lease_epoch=?,lease_owner=?,lease_expires_at=? WHERE id=?",
            )
            .bind(epoch + 1)
            .bind(owner)
            .bind(until)
            .bind(&rid)
            .execute(&mut *tx)
            .await?;
            sqlx::query("INSERT INTO loop_events(run_id,schema_version,kind,payload,created_at) VALUES(?,1,'claimed',?,strftime('%s','now'))")
            .bind(&rid).bind(self.records.encode_user_record(&json!({"schema_version":1,"run_id":rid,
                "generation":generation,"lease_epoch":epoch+1,"kind":"claimed"}))?)
            .execute(&mut *tx).await?;
            tx.commit().await?;
            drop(held);
            // RUN-SAVE A1: only a committed claim is kept, tagged with the counter its transaction
            // read right after the write; any later write by anyone moves that counter.
            if let Some(counter) = saved {
                self.records
                    .keep_saved_document(&run_key, counter, claimed.clone());
            }
            *run = claimed;
            self.records.invalidate(&[run_key]);
            Ok(true)
        }
    }

    /// How long a run's lease lasts after its claim or last renewal (renewed every 5 seconds).
    pub const RUN_LEASE_SECONDS: i64 = 90;

    /// A claimed run's lease from the plain run index alone (no decrypt): when it ends (unix
    /// seconds) and which loop process holds it. Recovery reads it before taking back a
    /// `running` run, so it never requeues one whose owning loop is alive and renewing it.
    pub async fn run_lease(&self, rid: &str) -> Result<RunLease> {
        let row: Option<(Option<i64>, Option<String>)> =
            sqlx::query_as("SELECT lease_expires_at,lease_owner FROM run_index WHERE id=?")
                .bind(rid)
                .fetch_optional(self.pool)
                .await?;
        let (until, owner) = row.unwrap_or_default();
        Ok(RunLease { until, owner })
    }

    /// Extend a running run's lease on the renewal connection: check the run's generation,
    /// status and epoch with a plain read (no writer lock), then one small UPDATE fenced on
    /// owner, epoch and `running`; the epoch moves with the generation at every claim.
    pub async fn renew_run_lease(
        &self,
        rid: &str,
        generation: &str,
        owner: &str,
        epoch: i64,
    ) -> Result<bool> {
        let pool = self.renewal_pool().await?;
        let raw: Option<Vec<u8>> = sqlx::query_scalar("SELECT value FROM docs WHERE key=?")
            .bind(format!("run:{rid}"))
            .fetch_optional(&pool)
            .await?;
        let Some(raw) = raw else { return Ok(false) };
        let run = self.records.unseal(&raw)?;
        if run["generation"] != generation
            || run["status"] != "running"
            || run["lease_epoch"] != epoch
        {
            return Ok(false);
        }
        let until = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)?
            .as_secs() as i64
            + Self::RUN_LEASE_SECONDS;
        let changed = sqlx::query(
            "UPDATE run_index SET lease_expires_at=? WHERE id=? AND lease_owner=? AND lease_epoch=? AND status='running'",
        )
        .bind(until)
        .bind(rid)
        .bind(owner)
        .bind(epoch)
        .execute(&pool)
        .await?
        .rows_affected();
        Ok(changed == 1)
    }

    /// A one-connection pool to this user's database used only for lease renewal, so a renewal
    /// queues for the writer lock on its own connection and waits up to the lease length instead
    /// of failing behind the shared pool's short busy wait while other runs write.
    async fn renewal_pool(&self) -> Result<SqlitePool> {
        use std::collections::HashMap;
        use std::path::PathBuf;
        use std::sync::{Mutex, OnceLock};
        static POOLS: OnceLock<Mutex<HashMap<PathBuf, SqlitePool>>> = OnceLock::new();
        let options =
            (*self.pool.connect_options())
                .clone()
                .busy_timeout(std::time::Duration::from_secs(
                    Self::RUN_LEASE_SECONDS as u64,
                ));
        let path = options.get_filename().to_path_buf();
        let pools = POOLS.get_or_init(Default::default);
        if let Some(pool) = pools.lock().unwrap().get(&path) {
            return Ok(pool.clone());
        }
        let pool = sqlx::sqlite::SqlitePoolOptions::new()
            .max_connections(1)
            .connect_with(options)
            .await?;
        Ok(pools.lock().unwrap().entry(path).or_insert(pool).clone())
    }

    /// A dedicated connection to the application database for loop liveness. The heartbeat and
    /// the readiness probe must not wait behind ordinary work for a slot in the shared pool:
    /// under load that wait passed the watchdog's limit and restarted a working loop.
    async fn liveness_pool(&self) -> Result<SqlitePool> {
        use std::collections::HashMap;
        use std::path::PathBuf;
        use std::sync::{Mutex, OnceLock};
        static POOLS: OnceLock<Mutex<HashMap<PathBuf, SqlitePool>>> = OnceLock::new();
        let path = self.root.join("db/app.db");
        let pools = POOLS.get_or_init(Default::default);
        if let Some(pool) = pools.lock().unwrap().get(&path) {
            return Ok(pool.clone());
        }
        let options = sqlx::sqlite::SqliteConnectOptions::new()
            .filename(&path)
            .busy_timeout(std::time::Duration::from_secs(5));
        let pool = sqlx::sqlite::SqlitePoolOptions::new()
            .max_connections(1)
            .connect_with(options)
            .await?;
        Ok(pools.lock().unwrap().entry(path).or_insert(pool).clone())
    }

    /// Join, or renew, this loop process's row in `loop_members` (one row per loop index,
    /// written every 2 s). Refused (`false`, nothing written) while a live member of another
    /// index was started with a different loop count, since two counts would serve some
    /// accounts twice. The caller holds its index's lock file, so an older row of its own index
    /// belongs to a process that is gone and is replaced.
    pub async fn beat_loop_member(
        &self,
        member: Member,
        owner: &str,
        state: MemberState,
    ) -> Result<bool> {
        let pool = self.liveness_pool().await?;
        // One statement, so the check and the write are one transaction.
        let written = sqlx::query(
            "INSERT INTO loop_members(idx,n,owner,started_at,updated_at,serving)
            SELECT ?1,?2,?3,unixepoch(),unixepoch(),?5 WHERE NOT EXISTS(SELECT 1 FROM loop_members
                WHERE idx<>?1 AND n<>?2 AND updated_at BETWEEN unixepoch()-?4 AND unixepoch())
            ON CONFLICT(idx) DO UPDATE SET n=excluded.n,owner=excluded.owner,
                started_at=CASE WHEN owner=excluded.owner THEN started_at ELSE excluded.started_at END,
                updated_at=excluded.updated_at,serving=excluded.serving",
        )
        .bind(member.index)
        .bind(member.loops)
        .bind(owner)
        .bind(MEMBER_FRESH_SECONDS)
        .bind(state == MemberState::Serving)
        .execute(&pool)
        .await?
        .rows_affected();
        Ok(written == 1)
    }

    /// The loop count when every loop `0..n` is live and serving (past its start-up recovery)
    /// and all live rows agree on `n`; `None` when a loop is missing, stale or still starting, or
    /// two counts are live at once. Readiness and the loop container's health check ask this.
    pub async fn loops_ready(&self) -> Result<Option<u32>> {
        let pool = self.liveness_pool().await?;
        let counts: Vec<(i64, i64)> = sqlx::query_as(
            "SELECT n,sum(serving) FROM loop_members
            WHERE updated_at BETWEEN unixepoch()-? AND unixepoch() AND idx<n GROUP BY n",
        )
        .bind(MEMBER_FRESH_SECONDS)
        .fetch_all(&pool)
        .await?;
        Ok(match counts.as_slice() {
            [(loops, live)] if loops == live => u32::try_from(*loops).ok(),
            _ => None,
        })
    }

    /// Owners (lease owner ids) of the live loop members, except loop `except` when given.
    pub async fn live_loop_owners(&self, except: Option<u32>) -> Result<Vec<String>> {
        let pool = self.liveness_pool().await?;
        Ok(sqlx::query_scalar(
            "SELECT owner FROM loop_members
            WHERE updated_at BETWEEN unixepoch()-? AND unixepoch() AND idx IS NOT ?",
        )
        .bind(MEMBER_FRESH_SECONDS)
        .bind(except)
        .fetch_all(&pool)
        .await?)
    }

    /// Give back the server run place `rid` holds (see `AdmissionEffects`).
    pub async fn release_run_place(&self, rid: &str) -> Result<()> {
        self.admission.release_run_place(rid).await
    }

    /// Give back the run places of loop processes not in `live`.
    pub async fn release_places_of_gone_loops(&self, live: &[String]) -> Result<()> {
        self.admission.release_places_of_gone_loops(live).await
    }

    /// Remove this loop's member row at the end of its drain.
    pub async fn leave_loop_members(&self, member: Member, owner: &str) -> Result<()> {
        sqlx::query("DELETE FROM loop_members WHERE idx=? AND owner=?")
            .bind(member.index)
            .bind(owner)
            .execute(self.app_pool)
            .await?;
        Ok(())
    }

    pub async fn acknowledge_loop_commands(&self) -> Result<usize> {
        // Every scan visits every busy account; most have nothing to acknowledge.
        let pending: bool = sqlx::query_scalar(
            "SELECT EXISTS(SELECT 1 FROM loop_commands WHERE acknowledged_at IS NULL)",
        )
        .fetch_one(self.pool)
        .await?;
        if !pending {
            return Ok(0);
        }
        // Take the write lock first: a deferred read that later writes fails at once with
        // "database is locked" when another writer commits in between; busy_timeout never applies.
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        let rows=sqlx::query("SELECT seq,run_id,schema_version,kind,payload FROM loop_commands WHERE acknowledged_at IS NULL ORDER BY seq LIMIT 128")
            .fetch_all(&mut *tx).await?;
        for row in &rows {
            let seq: i64 = row.get("seq");
            let run_id: String = row.get("run_id");
            let version: i64 = row.get("schema_version");
            let kind: String = row.get("kind");
            let payload = self.records.unseal(&row.get::<Vec<u8>, _>("payload"))?;
            if version != 1
                || payload["schema_version"] != 1
                || payload["run_id"] != run_id
                || payload["kind"] != kind
            {
                return Err(anyhow!("Unsupported or malformed loop command"));
            }
            sqlx::query("UPDATE loop_commands SET acknowledged_at=strftime('%s','now') WHERE seq=? AND acknowledged_at IS NULL")
                .bind(seq).execute(&mut *tx).await?;
            sqlx::query("INSERT INTO loop_events(run_id,schema_version,kind,payload,created_at) VALUES(?,1,'command_ack',?,strftime('%s','now'))")
                .bind(&run_id).bind(self.records.encode_user_record(&json!({"schema_version":1,
                    "run_id":run_id,"command_seq":seq,"kind":"command_ack"}))?)
                .execute(&mut *tx).await?;
        }
        tx.commit().await?;
        Ok(rows.len())
    }
}

pub(crate) mod background;

/// Events that replace the session's history checkpoint: a compaction or a major reorder.
/// Whether `run` differs from the stored completed `previous` only by a first status (flag
/// and note) recorded after publication, with that call's usage and activity rows.
fn closing_only_update(previous: &Value, run: &Value) -> bool {
    if !previous["closing"].is_null() || !run["closing"].is_object() {
        return false;
    }
    let strip = |value: &Value| {
        let mut value = value.clone();
        if let Some(object) = value.as_object_mut() {
            for key in [
                "closing",
                "closing_late",
                "closing_pending",
                "usage",
                "status_usage",
                "_activity_items",
                "updated_at",
            ] {
                object.remove(key);
            }
        }
        value
    };
    strip(previous) == strip(run)
}

fn reshapes_context(kind: &str) -> bool {
    matches!(kind, "context_compacted" | "context_reordered")
}

/// What a finished run keeps on disk: its input copy is emptied and its duplicate-result
/// tracking dropped, since later runs rebuild input from history and the session keeps the
/// tracking. A digest of the dropped input stays, so a later save still proves it holds the
/// same input. Runs that are not finished are returned unchanged. Identical to
/// `webagent_storage::recovery::finished_run`, which the engine cannot depend on; a root
/// test keeps the two in step.
/// Count a model step's tool calls into the run's `_tool_use`, once per model turn: a step saved
/// again (its interaction rows are then ignored) is not counted twice.
fn count_model_calls(run: &mut Value, payload: &Value) {
    let names: Vec<String> = payload["output"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|item| item["type"] == "function_call")
        .filter_map(|item| item["name"].as_str().map(str::to_owned))
        .collect();
    let turn = json!(crate::runtime::run::model_turn(run));
    if names.is_empty() || run["_tool_use_turn"] == turn {
        return;
    }
    run["_tool_use_turn"] = turn;
    for name in names {
        crate::runtime::policy::count_tool_use(run, &name, "calls");
    }
}

/// Whether `run` shows a failure notice in its chat: not uncertain, and failed, or paused or
/// stopped with a non-empty error. `sync_run_notice` writes the notice exactly then.
pub fn notice_shown(run: &Value) -> bool {
    let status = run["status"].as_str().unwrap_or("");
    let error = run["error"].as_str().is_some_and(|error| !error.is_empty());
    run["uncertain"] != true
        && (status == "failed" || (matches!(status, "paused" | "stopped") && error))
}

/// Whether `run` has ended (completed, cancelled or failed): the states [`finished_record`]
/// changes.
fn is_finished(run: &Value) -> bool {
    matches!(
        run["status"].as_str(),
        Some("completed" | "cancelled" | "failed")
    )
}

pub fn finished_record(run: &Value) -> Value {
    let mut record = run.clone();
    if matches!(
        record["status"].as_str(),
        Some("completed" | "cancelled" | "failed")
    ) {
        let emptied = record["input"].as_array().is_some_and(Vec::is_empty);
        if !(emptied && record["input_digest"].is_string()) {
            record["input_digest"] = json!(crate::digest(&record["input"]));
        }
        record["input"] = json!([]);
        if let Some(fields) = record.as_object_mut() {
            fields.remove("tool_result_projection");
        }
    }
    record
}

/// Name the failed provenance check of a compaction save, if any: the rejected payload is
/// rolled back with its transaction, so the error is the only record of why.
fn compaction_rejection(
    source: &[Value],
    source_bytes: usize,
    dropped: usize,
    source_digest: &str,
    segment_id: &str,
    expected_segment: &str,
) -> Option<String> {
    if source.is_empty() || source.len() != dropped {
        Some(format!(
            "{} source items for {dropped} dropped",
            source.len()
        ))
    } else if source_bytes > MAX_COMPACTION_SOURCE_BYTES {
        Some(format!(
            "source is {source_bytes} bytes, over {MAX_COMPACTION_SOURCE_BYTES}"
        ))
    } else if crate::digest(source) != source_digest {
        Some("source digest mismatch".to_owned())
    } else if segment_id != expected_segment {
        Some(format!("segment {segment_id}, expected {expected_segment}"))
    } else {
        None
    }
}

#[cfg(test)]
mod compaction_tests {
    use super::{compaction_rejection, finished_record};
    use serde_json::json;

    /// A finished run is stored without its input copy or duplicate-result tracking;
    /// a run still working keeps both.
    #[test]
    fn finished_runs_drop_their_input_copy_and_projection() {
        let run = |status| {
            json!({"id":"r","status":status,"input":[{"role":"user","content":"hi"}],
                "tool_result_projection":{"revision":2},"usage":{"input_tokens":5}})
        };
        let digest = crate::digest(&json!([{"role":"user","content":"hi"}]));
        for status in ["completed", "cancelled", "failed"] {
            let finished = finished_record(&run(status));
            assert_eq!(
                finished,
                json!({"id":"r","status":status,"input":[],"input_digest":digest,
                    "usage":{"input_tokens":5}})
            );
            // Trimming again keeps the digest of the input that was dropped.
            assert_eq!(finished_record(&finished), finished);
        }
        for status in ["running", "queued", "waiting_approval", "paused", "stopped"] {
            assert_eq!(finished_record(&run(status)), run(status));
        }
    }

    /// A source whose tool outputs the planner shortened for the summary can exceed 256 KiB.
    #[test]
    fn a_source_over_the_summary_source_limit_is_accepted() {
        let source = vec![
            json!({"role":"user","content":"read"}),
            json!({"type":"function_call_output","call_id":"a","output":"x".repeat(300_000)}),
        ];
        let bytes = serde_json::to_vec(&source).unwrap().len();
        let digest = crate::digest(&source);
        assert_eq!(
            compaction_rejection(&source, bytes, 2, &digest, "r-1", "r-1"),
            None
        );
        assert!(
            compaction_rejection(&source, 5_000_000, 2, &digest, "r-1", "r-1")
                .unwrap()
                .starts_with("source is 5000000 bytes")
        );
        assert_eq!(
            compaction_rejection(&source, bytes, 2, &digest, "r-2", "r-1").unwrap(),
            "segment r-2, expected r-1"
        );
    }

    #[test]
    fn decided_parked_run_is_indexed_for_the_scheduler() {
        let parked = |status| serde_json::json!({"status":status,"parked":true});
        assert_eq!(super::index_status(&parked("waiting_approval")), "parked");
        assert_eq!(super::index_status(&parked("paused")), "parked");
        assert_eq!(super::index_status(&parked("queued")), "queued");
        assert_eq!(super::index_status(&parked("running")), "running");
        assert_eq!(super::index_status(&parked("completed")), "completed");
    }
}
