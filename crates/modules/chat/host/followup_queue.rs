//! Durable followup admission and safe delivery at Rust execution boundaries.
use crate::store::participation::ParticipationStoreExt;
use crate::store::session::FollowupQueueStoreExt;
use crate::store::StoreRootExt;
use crate::*;
use webagent_access_host_storage::AccessPolicyStore;
fn successor_id(app: &App, sid: &str, entry: &Value) -> Result<String> {
    webagent_engine::runtime::followup::successor_id(app.store.current_user_id(), sid, entry)
}
pub(crate) use webagent_chat::followup::{idle_ledger, public, public_entry};
/// Why a chat's queue waits while one of its runs has an uncertain write to review.
pub(crate) const RECOVERY_HOLD: &str = "Existing write outcome requires recovery";
const SHUTOFF_HOLD: &str = "Global shutoff is active";
const ACCESS_HOLD: &str = "Agent access unavailable";
const MODEL_HOLD: &str = "Model unavailable; restore access then resume queue";
/// Retired: a waiting run is no longer recorded as a hold. Stored queues may still carry it.
const EXISTING_WORK_HOLD: &str = "Existing work must be resolved before queue delivery";
/// A stored queue's entries. The queue read validates them, so this is only a guard: a
/// malformed record reads as an empty queue instead of panicking the scheduler loop.
fn entries(q: &Value) -> &[Value] {
    q["entries"].as_array().map_or(&[], Vec::as_slice)
}
/// Condition holds lift once their cause is gone; decision holds wait for the user's
/// next message or an explicit resume. Reached only with no active run and no shutoff.
async fn condition_cleared(app: &App, s: &str, q: &Value) -> Result<bool> {
    Ok(match q["reason"].as_str().unwrap_or("") {
        EXISTING_WORK_HOLD | SHUTOFF_HOLD => true,
        ACCESS_HOLD | MODEL_HOLD => {
            let Some(e) = entries(&q)
                .iter()
                .find(|e| e["status"] == "pending" && e["review_status"] == "acceptable")
            else {
                return Ok(false);
            };
            let agent = e["agent_id"].as_str().unwrap_or("shared_default");
            queue_access(app, s, agent).await?.admitted()
                && app.run_candidate(&e["template"]).await.is_ok()
        }
        _ => false,
    })
}
/// The access the queue starts chat `s`'s next run with: the chat's own (a hidden Designer chat
/// lifts its owner), as the run itself gets, never the person's plain access to `agent`.
pub(crate) async fn queue_access(
    app: &App,
    s: &str,
    agent: &str,
) -> Result<webagent_access::authority::LiveAccess> {
    crate::shared_chat::live_access(&app.store, app.store.current_user_id(), s, agent).await
}
fn unsent(q: &Value) -> bool {
    entries(q)
        .iter()
        .any(|e| matches!(e["status"].as_str(), Some("pending" | "reviewing" | "held")))
}
/// Whether messages wait in the held queue of chat `s`.
pub(crate) async fn holds_messages(app: &App, s: &str) -> Result<bool> {
    let q = app.store.followup_queue(s).await?;
    Ok(q["held"] == true && unsent(&q))
}
pub(crate) async fn should_queue(app: &App, s: &str) -> Result<bool> {
    let q = app.store.followup_queue(s).await?;
    Ok(q["held"] == true
        || unsent(&q)
        || app
            .store
            .get(&format!("manager_pending:{s}"))
            .await?
            .is_some()
        || app
            .store
            .active_runs_for(s)
            .await?
            .iter()
            .any(|r| r["session_id"] == s && !terminal(status(r))))
}
pub(crate) fn prepared_entry(
    prepared: api::chat::PreparedMessage,
    choice: &str,
) -> (Value, Vec<(String, Value)>) {
    let id = prepared.message["run_id"].as_str().unwrap().to_owned();
    let mut template = Value::Null;
    let mut review = Value::Null;
    let mut docs = vec![];
    for (key, value) in prepared.docs {
        if key.starts_with("run:") {
            template = value;
        } else if key.starts_with("manager_review:") {
            template = value["run"].clone();
            review = value;
        } else if !key.starts_with("manager_pending:") {
            docs.push((key, value));
        }
    }
    let e = json!({"id":id,"message_id":format!("user:{id}"),"session_id":template["session_id"],"agent_id":template["agent_id"],"revision":0,"choice":choice,"status":if review.is_null(){"pending"}else{"reviewing"},"content":prepared.message["content"],"context_content":prepared.message.get("context_content").unwrap_or(&prepared.message["content"]),"attachments":prepared.result["attachments"],"agent_message":prepared.message["agent_message"],"template":template,"review":review,"review_status":if review.is_null(){"acceptable"}else{"pending_review"},"created_at":now(),"consuming_run_id":null});
    (e, docs)
}
pub(crate) async fn submit(
    app: &App,
    s: &str,
    body: &Value,
) -> std::result::Result<Value, ApiError> {
    if crate::shared_chat::actor(app) != app.store.current_user_id() {
        return Err(ApiError(
            StatusCode::FORBIDDEN,
            "Private delivery controls belong to the conversation owner".into(),
        ));
    }
    let prepared = api::chat::prepare_followup(app, s, body).await?;
    // Delivered at the run's next model step; a running tool call is detached for it.
    let (mut e, docs) = prepared_entry(prepared, "steer");
    // A compaction-only run takes it once its summary is done, unless the user sends it now.
    if app
        .store
        .active_runs_for(s)
        .await?
        .iter()
        .any(|r| r["session_id"] == s && r["compaction_only"] == true && !terminal(status(r)))
    {
        e["wait"] = json!("compaction");
    }
    let id = e["id"].as_str().unwrap().to_owned();
    let result = json!({"run_id":null,"submission_id":id,"message_id":e["message_id"],"delivery_state":"queued","queue_entry":public_entry(&e),"attachments":e["attachments"]});
    let message_id = e["message_id"].clone();
    let result = app
        .store
        .followup_submit(
            s,
            e,
            docs,
            body["client_message_id"].as_str().unwrap(),
            &digest(body),
            &result,
        )
        .await
        .map_err(|e| conflict(&e.to_string()))?;
    let agent = session_agent_id(app, s).await?;
    api::chat::record_admitted_turn(app, &agent, &message_id).await;
    Ok(result)
}
/// A failed review does not use up one of its sender's messages.
async fn uncount(app: &App, review: &Value) {
    if let Err(error) = webagent_store_host::review_outcome::uncount(&app.store, review).await {
        tracing::warn!("Failed review stays counted as a message: {error}");
    }
}
async fn review_entry(app: App, s: String, e: Value) -> Result<()> {
    let limits = webagent_manager::limits::of(&e["review"]);
    let app_at_once = webagent_manager::decision_settings::Settings::live().app_at_once;
    let agent = e["review"]["agent_id"].as_str().unwrap_or("");
    let Some(_place) = webagent_manager::limits::Place::take(agent, &limits, app_at_once) else {
        return Ok(());
    };
    let id = e["id"].as_str().unwrap();
    let revision = e["revision"].as_u64().unwrap_or(0);
    if e["template"]["requester_user_id"]
        .as_str()
        .is_some_and(|actor| actor != app.store.current_user_id())
    {
        return Ok(());
    }
    if !app.store.participation_allows_run(&e["template"]).await? {
        return Ok(());
    }
    let mut quota = e["template"].clone();
    quota["id"] = json!(format!(
        "followup-review:{}:{}:{id}",
        app.store.current_user_id(),
        s
    ));
    match app.store.requester_claim_ready(&quota).await {
        Ok(true) => {}
        Ok(false) => return Ok(()),
        Err(error) if crate::store::limit_refusal(&error) => return Ok(()),
        Err(error) => return Err(error),
    }
    let mut r = e["review"].clone();
    r["run"]["id"] = quota["id"].clone();
    r["run"]["requester_user_id"] = json!(app.store.current_user_id());
    r["status"] = json!("reviewing");
    r["deadline"] = json!(now() + 50);
    if !app
        .store
        .followup_review_cas(&s, id, revision, "reviewing", Some(&r))
        .await?
    {
        return Ok(());
    }
    // Ends within 45 s; a message passed on unreviewed carries `not_reviewed`.
    let verdict = crate::manager::judge_followup(&app, &mut r).await;
    let (state, review_status) = match verdict {
        Ok(crate::manager::Verdict::Acceptable) => ("pending", "acceptable"),
        Ok(crate::manager::Verdict::Unacceptable) => ("rejected", "unacceptable"),
        // Nothing sends a failed review again, so it ends here instead of waiting forever.
        Err(error) => {
            r["failure"] = json!(webagent_manager::scheduler::note_failure(&r, &error));
            ("rejected", "review_error")
        }
    };
    r["status"] = json!(review_status);
    if review_status == "review_error" {
        uncount(&app, &r).await;
    }
    // Choice changes during review must survive; a fresh revision only changes the
    // gate result, and cancellation always wins over a late provider verdict.
    let current = app.store.followup_queue(&s).await?;
    if let Some(current) = entries(&current).iter().find(|x| x["id"] == id) {
        let saved = app
            .store
            .followup_review_cas(
                &s,
                id,
                current["revision"].as_u64().unwrap_or(0),
                state,
                Some(&r),
            )
            .await?;
        if saved {
            webagent_store_host::review_outcome::record(&app.store, &r).await;
        }
    }
    app.store.reconcile_requester_slots().await?;
    Ok(())
}
/// Returns what it found to act on: (a staged notice, or a failed delivery read; a ledger that
/// is not idle).
pub(crate) async fn scheduler_tick(app: &App) -> Result<(bool, bool)> {
    let notices = match crate::session_messaging::deliver_notices(app).await {
        Ok(found) => found,
        Err(error) => {
            tracing::warn!("Session notice delivery deferred: {error}");
            true
        }
    };
    let mut ledgers = false;
    let queues = app
        .store
        .list(webagent_chat::followup::LEDGER_PREFIX)
        .await?;
    for q in queues {
        let s = q["session_id"].as_str().unwrap_or("").to_owned();
        if s.is_empty() || idle_ledger(&q) {
            continue;
        }
        ledgers = true;
        // One unreadable or failing ledger defers only its own session.
        if let Err(error) = tick_session(app, &s).await {
            tracing::warn!(session_id = %s, "Followup queue reconciliation deferred: {error}");
        }
    }
    Ok((notices, ledgers))
}

async fn tick_session(app: &App, s: &str) -> Result<()> {
    let s = s.to_owned();
    // Archived or deleted chats retain history, but cannot dispatch work.
    // Skip them here so one inactive ledger cannot stall other conversations.
    let Some(session) = app.store.get(&format!("session:{s}")).await? else {
        return Ok(());
    };
    if session["status"].as_str().unwrap_or("active") != "active" {
        return Ok(());
    }
    crate::session_messaging::revalidate(app, &s).await?;
    let q = app.store.followup_queue(&s).await?;
    for e in entries(&q) {
        if e["review_status"] == "pending_review" {
            tokio::spawn(review_entry(app.clone(), s.clone(), e.clone()));
        } else if e["review_status"] == "reviewing"
            && e["review"]["deadline"].as_u64().unwrap_or(0) <= now()
        {
            let mut r = e["review"].clone();
            r["status"] = json!("review_error");
            let interrupted = anyhow!("Manager review was interrupted");
            r["failure"] = json!(webagent_manager::scheduler::note_failure(&r, &interrupted));
            uncount(app, &r).await;
            let saved = app
                .store
                .followup_review_cas(
                    &s,
                    e["id"].as_str().unwrap(),
                    e["revision"].as_u64().unwrap_or(0),
                    "rejected",
                    Some(&r),
                )
                .await?;
            if saved {
                webagent_store_host::review_outcome::record(&app.store, &r).await;
            }
        }
    }
    if app.shutoff().await? {
        app.store.followup_hold(&s, SHUTOFF_HOLD).await?;
        return Ok(());
    }
    let active = app.store.active_runs_for(&s).await?;
    // A run parked on an approval leaves the conversation free for the next run.
    if let Some(r) = active
        .iter()
        .find(|r| r["session_id"] == s && r["parked"] != true)
    {
        // Delivery simply waits for live work; only an uncertain write is recorded
        // as a hold, because it needs a decision before anything runs again.
        if r["uncertain"] == true
            && matches!(
                status(r),
                "stopped" | "paused" | "recovery" | "waiting_external"
            )
        {
            app.store.followup_hold(&s, RECOVERY_HOLD).await?;
        }
        return Ok(());
    }
    if app
        .store
        .get(&format!("manager_pending:{s}"))
        .await?
        .is_some()
    {
        return Ok(());
    }
    if q["held"] == true {
        if !condition_cleared(app, &s, &q).await? {
            return Ok(());
        }
        let reason = q["reason"].as_str().unwrap_or("").to_owned();
        app.store.followup_release_hold(&s, &reason).await?;
        return Ok(());
    }
    let latest = app.store.followup_last_run(&s).await?;
    // The person's answer to a request takes work that had stopped or failed before it up again.
    if latest.as_ref().is_some_and(|r| {
        matches!(status(r), "failed" | "cancelled")
            && q["resumed_after_run_id"] != r["id"]
            && !entries(&q)
                .iter()
                .any(|e| e["status"] == "pending" && e["resumes_run"] == r["id"])
    }) {
        app.store
            .followup_hold(
                &s,
                "Previous run stopped or failed; resume the queue when ready",
            )
            .await?;
        return Ok(());
    }
    // Steers left when a run ended start the next run together (`followup_consume`).
    let picked = webagent_chat::followup::next_run(entries(&q));
    let Some(e) = picked.first() else {
        return Ok(());
    };
    let agent = e["agent_id"].as_str().unwrap_or("shared_default");
    let access = queue_access(app, &s, agent).await?;
    if !access.admitted() {
        app.store.followup_hold(&s, ACCESS_HOLD).await?;
        return Ok(());
    }
    // Both ceilings are account-wide, so they count the account's live runs, not this
    // conversation's.
    let live = app.store.live_run_count().await?;
    if live >= app.runtime.read().await.scheduler.max_unresolved_runs
        || access
            .account_run_limit()
            .is_some_and(|limit| live >= limit as usize)
    {
        return Ok(());
    }
    let mut next = e["template"].clone();
    if app.run_candidate(&next).await.is_err() {
        app.store.followup_hold(&s, MODEL_HOLD).await?;
        return Ok(());
    }
    next["id"] = json!(successor_id(app, &s, &e)?);
    next["created_at"] = json!(now());
    next["updated_at"] = json!(now());
    app.store
        .followup_consume(&s, "next_run", &mut next)
        .await?;
    Ok(())
}

#[cfg(test)]
mod lifecycle_tests {
    use super::*;
    use crate::store::session::FollowupQueueStoreExt;
    #[test]
    fn only_unheld_ledgers_with_finished_entries_are_skipped() {
        assert!(idle_ledger(&json!({"session_id":"s","entries":[]})));
        assert!(idle_ledger(&json!({"session_id":"s"})));
        assert!(idle_ledger(&json!({"session_id":"s","entries":[
            {"status":"delivered"},{"status":"cancelled"},{"status":"rejected"}]})));
        assert!(!idle_ledger(
            &json!({"session_id":"s","entries":[],"held":true})
        ));
        for live in ["pending", "reviewing", "held", "queued"] {
            assert!(
                !idle_ledger(&json!({"session_id":"s","entries":[
                {"status":"delivered"},{"status":live}]})),
                "{live}"
            );
        }
        assert!(!idle_ledger(&json!({"session_id":"s","entries":[{}]})));
    }
    /// The queue's run ceilings are account-wide: a live run in another conversation counts,
    /// so with a ceiling of 1 the queued message does not start a run.
    #[tokio::test]
    async fn queue_ceiling_counts_live_runs_in_other_conversations() {
        let (_root, app) = crate::runtime_tests::fixture().await;
        app.runtime.write().await.scheduler.max_unresolved_runs = 1;
        let sid = crate::runtime_tests::conversation(&app).await;
        let e = json!({"id":"message_q","message_id":"user:message_q","session_id":sid,"agent_id":"shared_default","revision":0,"choice":"steer","status":"pending","review_status":"acceptable","content":"pending","context_content":"pending","attachments":[]});
        app.store
            .followup_submit(&sid, e, vec![], "submit", "digest", &json!({}))
            .await
            .unwrap();
        let other_sid = crate::runtime_tests::conversation(&app).await;
        let mut other = json!({"id":"other-live","session_id":other_sid,"agent_id":"shared_default","status":"running"});
        app.save_override(&mut other).await.unwrap();
        scheduler_tick(&app).await.unwrap();
        assert!(app.store.active_runs_for(&sid).await.unwrap().is_empty());
    }

    #[tokio::test]
    async fn inactive_ledgers_cannot_block_other_sessions_or_create_orphan_runs() {
        let (_root, app) = crate::runtime_tests::fixture().await;
        for sid in ["a_archived", "b_deleted", "c_active"] {
            app.store
                .put(
                    &format!("session:{sid}"),
                    &json!({"id":sid,"status":"active","agent_id":"shared_default"}),
                )
                .await
                .unwrap();
            let e = json!({"id":format!("message_{sid}"),"message_id":format!("user:message_{sid}"),"session_id":sid,"agent_id":"shared_default","revision":0,"choice":"steer","status":"pending","review_status":"acceptable","content":"pending","context_content":"pending","attachments":[]});
            app.store
                .followup_submit(sid, e, vec![], "submit", "digest", &json!({}))
                .await
                .unwrap();
        }
        app.store
            .put(
                "session:a_archived",
                &json!({"id":"a_archived","status":"archived"}),
            )
            .await
            .unwrap();
        sqlx::query("DELETE FROM docs WHERE key='session:b_deleted'")
            .execute(&app.store.pool)
            .await
            .unwrap();
        app.store
            .put("control", &json!({"shutoff":true}))
            .await
            .unwrap();
        // An unreadable ledger sorted first defers only its own session.
        app.store
            .put(
                "session:0_bad",
                &json!({"id":"0_bad","status":"active","agent_id":"shared_default"}),
            )
            .await
            .unwrap();
        app.store
            .put(
                "followup_queue:0_bad",
                &json!({"schema_version":2,"session_id":"0_bad"}),
            )
            .await
            .unwrap();
        scheduler_tick(&app).await.unwrap();
        assert_eq!(
            app.store.followup_queue("c_active").await.unwrap()["held"],
            true
        );
        for sid in ["a_archived", "b_deleted"] {
            assert_eq!(app.store.followup_queue(sid).await.unwrap()["held"], false);
            assert!(app
                .store
                .followup_hold(sid, "must not dispatch")
                .await
                .is_err());
        }
        assert!(app.store.active_runs().await.unwrap().is_empty());
    }
    /// An answer given after the work stopped takes it up again; one that was waiting when the
    /// person pressed Stop is held like any other message.
    #[tokio::test]
    async fn an_answer_resumes_only_the_run_that_ended_before_it() {
        for before in [true, false] {
            let (_root, app) = crate::runtime_tests::fixture().await;
            let sid = crate::runtime_tests::conversation(&app).await;
            let id = crate::runtime_tests::queued(&app, &sid).await;
            let mut run = app.run(&id).await.unwrap();
            run["status"] = json!("cancelled");
            app.save(&mut run).await.unwrap();
            let e = json!({"id":"m","message_id":"user:m","session_id":sid,"agent_id":"shared_default","revision":0,"choice":"steer","status":"pending","review_status":"acceptable","content":"answer","context_content":"answer","attachments":[],"platform_notice":{"label":"Background update","notices":[]},"asked_by_runs":[id],"resumes_run":if before { json!(id) } else { Value::Null }});
            app.store
                .followup_submit(&sid, e, vec![], "submit", "digest", &json!({}))
                .await
                .unwrap();
            tick_session(&app, &sid).await.unwrap();
            // The entry names no model, so one that passes the stopped run is held for that.
            let queue = app.store.followup_queue(&sid).await.unwrap();
            let reason = if before {
                MODEL_HOLD
            } else {
                "Previous run stopped or failed; resume the queue when ready"
            };
            assert_eq!(queue["reason"], reason);
        }
    }
    /// A visitor's message that waits behind an earlier reply is held, not run, once the owner
    /// chooses Registered.
    #[tokio::test]
    async fn a_visitors_waiting_followup_is_held_under_registered() {
        use webagent_access_host_storage::AccountsInit;
        use webagent_accounts_host::AccountsStore;
        let (_root, app) = crate::runtime_tests::fixture().await;
        let choose = |visitors: bool| json!({"visitor_access":visitors});
        crate::runtime_tests::set_member_access(&app, "shared_default", choose(true)).await;
        app.store.set_registration_policy("open").unwrap();
        let guest = app.store.create_guest_account().await.unwrap();
        let mut caller = app.clone();
        let id = guest["user_id"].as_str().unwrap();
        caller.store = app.store.for_user(id).await.unwrap();
        let sid = crate::runtime_tests::conversation(&caller).await;
        let e = json!({"id":"message_v","message_id":"user:message_v","session_id":sid,"agent_id":"shared_default","revision":0,"choice":"steer","status":"pending","review_status":"acceptable","content":"pending","context_content":"pending","attachments":[]});
        caller
            .store
            .followup_submit(&sid, e, vec![], "submit", "digest", &json!({}))
            .await
            .unwrap();
        let access = |app: App, sid: String| async move {
            queue_access(&app, &sid, "shared_default")
                .await
                .unwrap()
                .admitted()
        };
        assert!(access(caller.clone(), sid.clone()).await);
        crate::runtime_tests::set_member_access(&app, "shared_default", choose(false)).await;
        assert!(!access(caller.clone(), sid.clone()).await);
        scheduler_tick(&caller).await.unwrap();
        let queue = caller.store.followup_queue(&sid).await.unwrap();
        assert_eq!(
            (queue["held"].clone(), queue["reason"].clone()),
            (json!(true), json!(ACCESS_HOLD))
        );
        assert!(caller.store.active_runs_for(&sid).await.unwrap().is_empty());
    }
    // Condition holds lift on their own once the cause is gone; decision holds stay.
    #[tokio::test]
    async fn condition_holds_release_without_resume_and_decision_holds_stay() {
        let (_root, app) = crate::runtime_tests::fixture().await;
        let sid = "held";
        app.store
            .put(
                &format!("session:{sid}"),
                &json!({"id":sid,"status":"active","agent_id":"shared_default"}),
            )
            .await
            .unwrap();
        let e = json!({"id":"message_held","message_id":"user:message_held","session_id":sid,"agent_id":"shared_default","revision":0,"choice":"steer","status":"pending","review_status":"acceptable","content":"pending","context_content":"pending","attachments":[]});
        app.store
            .followup_submit(sid, e, vec![], "submit", "digest", &json!({}))
            .await
            .unwrap();
        app.store
            .put("control", &json!({"shutoff":false}))
            .await
            .unwrap();
        for reason in [EXISTING_WORK_HOLD, SHUTOFF_HOLD] {
            app.store.followup_hold(sid, reason).await.unwrap();
            scheduler_tick(&app).await.unwrap();
            assert_eq!(app.store.followup_queue(sid).await.unwrap()["held"], false);
        }
        for reason in [
            RECOVERY_HOLD,
            "Previous run stopped or failed; resume the queue when ready",
        ] {
            app.store.followup_hold(sid, reason).await.unwrap();
            scheduler_tick(&app).await.unwrap();
            let q = app.store.followup_queue(sid).await.unwrap();
            assert_eq!(
                (q["held"].clone(), q["reason"].clone()),
                (json!(true), json!(reason))
            );
        }
    }
}
