//! Persistent participation and follow-up admission share the conversation writer.
use super::*;
use crate::naming::SessionNamingStoreExt;
use crate::review_outcome;
use crate::session::ChatSessionStoreExt;
use crate::session::FollowupQueueStoreExt;
use webagent_access::chat_people;
use webagent_engine::runtime::speakers;
use webagent_person_requests::requests;
/// Log the database kind and driver text of a database error from the message admission
/// write, without changing the error: its text, type and chain, and so the answer the send
/// route gives, stay as they were. No account, agent or session id and no path.
pub fn note_admission_database_error(error: &anyhow::Error) {
    for cause in error.chain() {
        if let Some(database) = cause.downcast_ref::<sqlx::Error>() {
            let text = match database {
                sqlx::Error::Database(_)
                | sqlx::Error::Io(_)
                | sqlx::Error::PoolTimedOut
                | sqlx::Error::PoolClosed
                | sqlx::Error::WorkerCrashed => database.to_string(),
                _ => "other database error".into(),
            };
            tracing::warn!(
                database = "account",
                site = "admit_shared_message",
                cause = %text,
                "Message admission database error"
            );
            return;
        }
    }
}

use webagent_chat::shared::participation_state as state;
/// The record of the message of run `rid` (null when it has none); `None` when the message may
/// not enter the agent's context.
async fn readable_meta(store: &Store, sid: &str, rid: &str) -> Result<Option<Value>> {
    let meta = store
        .get(&format!("message_meta:{rid}"))
        .await?
        .unwrap_or_default();
    if meta["context_eligible"] == false || meta["queued"] == true {
        return Ok(None);
    }
    let queue = store.followup_queue(sid).await?;
    let waiting = queue["entries"]
        .as_array()
        .into_iter()
        .flatten()
        .any(|entry| entry["id"] == rid && entry["status"] != "delivered");
    Ok((!waiting).then_some(meta))
}
/// `meta` of a message; a background notice (`platform_notice`) shows as the app's own report, as
/// in the owner's private queue, though it starts a run of the person behind it.
fn message_meta(message: &Value, mut meta: Value) -> Value {
    if let Some(label) = message["platform_notice"]["label"].as_str() {
        meta["message_kind"] = json!("agent_message");
        meta["author_name"] = json!(label);
        meta["platform_notice"] = message["platform_notice"].clone();
    }
    meta
}
/// Test-only fault: an admission to a chat named here fails right after its slot is
/// reserved, as a crash between the two databases would (admission-lock design W2). Each name
/// fails once.
#[cfg(any(test, feature = "test-support"))]
pub static FAIL_AFTER_RESERVE: std::sync::Mutex<std::collections::BTreeSet<String>> =
    std::sync::Mutex::new(std::collections::BTreeSet::new());
/// Store methods of this file as a root-local extension trait (root split S1): the root's
/// `Store` can become a plain alias of the storage handle once no inherent impl remains.
#[allow(async_fn_in_trait)]
pub trait ParticipationStoreExt {
    async fn shared_model_context(&self, sid: &str) -> Result<Vec<Value>>;
    async fn set_participation(
        &self,
        sid: &str,
        actor: &str,
        active: bool,
        expected: u64,
        request_id: &str,
    ) -> Result<Value>;
    async fn admit_shared_message_in(
        &self,
        docs: Vec<(String, Value)>,
        sid: &str,
        kind: &str,
        message: &Value,
    ) -> Result<Value>;
    /// As [`Self::admit_shared_message`], in the caller's transaction on this account's database.
    /// Its commit is the caller's, and so is dropping the chat's cached context after it.
    async fn admit_shared_message_on(
        &self,
        tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
        docs: Vec<(String, Value)>,
        sid: &str,
        kind: &str,
        message: &Value,
    ) -> Result<Value>;
    async fn activate_message(
        &self,
        tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
        sid: &str,
        kind: &str,
        message: &Value,
        docs: Vec<(String, Value)>,
        current: &Value,
    ) -> Result<()>;
    async fn queued_sessions(&self) -> Result<Vec<String>>;
    async fn dispatch_work_pending(&self) -> Result<bool>;
    async fn unmark_queue(
        &self,
        tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
        sid: &str,
    ) -> Result<()>;
    /// Drops the messages waiting in `session`'s queue that `keep` rejects: their reviews are
    /// refused and no model reads them. The caller saves the changed `session` in `tx`. How many
    /// were dropped.
    async fn drop_queued(
        &self,
        tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
        sid: &str,
        session: &mut Value,
        keep: impl Fn(&Value) -> bool + Send,
    ) -> Result<usize>;
    async fn model_message_allowed(&self, sid: &str, rid: &str) -> Result<bool>;
    async fn model_chat_page(&self, sid: &str, after: i64, limit: i64) -> Result<Value>;
    async fn model_search_hit_allowed(&self, hit: &Value) -> Result<bool>;
    async fn participation_state(&self, sid: &str) -> Result<Value>;
    async fn participation_allows_run(&self, run: &Value) -> Result<bool>;
    async fn require_participation(
        &self,
        tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
        run: &Value,
    ) -> Result<()>;
    /// Admit one message in the chat owner's account database. A database error from it is
    /// logged with that database kind and returned unchanged (long chat fault, 12-02: two
    /// sends failed with "database is locked" after the 5 s busy timeout, and the log did not
    /// say which database).
    async fn admit_shared_message(
        &self,
        docs: Vec<(String, Value)>,
        sid: &str,
        kind: &str,
        message: &Value,
    ) -> Result<Value>;
    /// Returns whether any session had queued messages (work the pass found).
    async fn drain_message_queues(&self) -> Result<bool>;
}
impl ParticipationStoreExt for Store {
    async fn shared_model_context(&self, sid: &str) -> Result<Vec<Value>> {
        let rows =
            sqlx::query("SELECT run_id,role,content FROM chat WHERE session_id=? ORDER BY seq")
                .bind(sid)
                .fetch_all(&self.pool)
                .await?;
        let legacy = self.followup_queue(sid).await?;
        let excluded: std::collections::HashSet<String> = legacy["entries"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|entry| entry["status"] != "delivered")
            .filter_map(|entry| entry["id"].as_str().map(str::to_owned))
            .collect();
        let mut input = Vec::new();
        for row in rows {
            let rid: String = row.get("run_id");
            if excluded.contains(&rid) {
                continue;
            }
            if self
                .get(&format!("message_meta:{rid}"))
                .await?
                .is_some_and(|meta| meta["context_eligible"] == false || meta["queued"] == true)
            {
                continue;
            }
            let role: String = row.get("role");
            if !matches!(role.as_str(), "user" | "assistant") {
                continue;
            }
            let mut content = self.unseal(&row.get::<Vec<u8>, _>("content"))?;
            if role == "user" {
                if let Some(meta) = self.get(&format!("message_meta:{rid}")).await? {
                    if meta["context_eligible"] == true && meta["context_content"].is_string() {
                        content = meta["context_content"].clone();
                    }
                }
                if let Some(raw) = sqlx::query_scalar::<_, Vec<u8>>(
                    "SELECT item FROM interactions WHERE session_id=? AND run_id=? AND step='user'",
                )
                .bind(sid)
                .bind(&rid)
                .fetch_optional(&self.pool)
                .await?
                {
                    let admitted = self.unseal(&raw)?;
                    if admitted["role"] == "user" && admitted["content"].is_string() {
                        content = admitted["content"].clone();
                    }
                }
            }
            if let Some(text) = content.as_str() {
                input.push(json!({"role":role,"content":text}));
            }
        }
        // A participant receives public history, never the storage owner's private
        // execution interactions, compaction checkpoints or diagnostic records.
        Ok(input)
    }

    async fn set_participation(
        &self,
        sid: &str,
        actor: &str,
        active: bool,
        expected: u64,
        request_id: &str,
    ) -> Result<Value> {
        self.background_index().await?;
        let _context_guard = self.context_gate.write().await;
        let key = format!("session:{sid}");
        let receipt = format!("receipt:session:{sid}:participation:{actor}:{request_id}");
        let input = json!({"active":active,"expected_revision":expected});
        let mut tx = self.pool.begin().await?;
        sqlx::query("UPDATE docs SET key=key WHERE key=?")
            .bind(&key)
            .execute(&mut *tx)
            .await?;
        if let Some(raw) = sqlx::query_scalar::<_, Vec<u8>>("SELECT value FROM docs WHERE key=?")
            .bind(&receipt)
            .fetch_optional(&mut *tx)
            .await?
        {
            let saved = self.unseal(&raw)?;
            if saved["input"] != input {
                return Err(anyhow!("Identifier reused"));
            }
            return Ok(saved["result"].clone());
        }
        self.require_active_session(&mut tx, sid).await?;
        let raw: Vec<u8> = sqlx::query_scalar("SELECT value FROM docs WHERE key=?")
            .bind(&key)
            .fetch_one(&mut *tx)
            .await?;
        let mut session = self.unseal(&raw)?;
        let mut current = state(&session);
        if current["revision"].as_u64().unwrap_or(0) != expected {
            return Err(anyhow!("Participation revision changed"));
        }
        if current["active"] != active {
            current["active"] = json!(active);
            current["revision"] = json!(expected + 1);
            current["generation"] = json!(current["generation"].as_u64().unwrap_or(0) + 1);
            current["actor_id"] = json!(actor);
            session["participation"] = current.clone();
            if !active {
                self.cancel_session_followups(&mut tx, sid).await?;
                if matches!(
                    session["auto_naming"]["stage"].as_str(),
                    Some("waiting_turn" | "queued" | "generating" | "failed")
                ) {
                    session["auto_naming"]["stage"] = json!("cancelled");
                    session["auto_naming"]["claim"] = Value::Null;
                    session["auto_naming"]["lease_until"] = json!(0);
                    session["auto_naming"]["source"] = Value::Null;
                    session["auto_naming"]["system_plan"] = Value::Null;
                    sqlx::query("DELETE FROM docs WHERE key=?")
                        .bind(format!("session_naming:{sid}"))
                        .execute(&mut *tx)
                        .await?;
                }
                if let Some(queue) = session["message_queue"].as_array() {
                    for item in queue {
                        if let Some(rid) = item["message"]["run_id"].as_str() {
                            for pair in item["docs"].as_array().into_iter().flatten() {
                                let reviewed = pair[0]
                                    .as_str()
                                    .is_some_and(|key| key.starts_with("manager_review:"));
                                if reviewed {
                                    review_outcome::refused_in(self, &mut tx, sid, rid, &pair[1])
                                        .await?;
                                }
                            }
                            self.write_document(&mut tx,&format!("message_meta:{rid}"),&message_meta(&item["message"], json!({"author_id":item["message"]["author_id"],"context_eligible":false,"queued":false}))).await?;
                        }
                    }
                }
                session["message_queue"] = json!([]);
                session["queue_revision"] =
                    json!(session["queue_revision"].as_u64().unwrap_or(0) + 1);
                let rows=sqlx::query("SELECT d.key,d.value FROM docs d JOIN run_index r ON d.key='run:'||r.id WHERE r.session_id=? AND r.status NOT IN ('completed','cancelled','failed')").bind(sid).fetch_all(&mut *tx).await?;
                for row in rows {
                    let run_key: String = row.get("key");
                    let mut run = self
                        .decode_document(&mut tx, &row.get::<Vec<u8>, _>("value"))
                        .await?;
                    if run["context_hydration_pending"] == true {
                        let rid = run["id"]
                            .as_str()
                            .ok_or_else(|| anyhow!("Run identity missing"))?;
                        self.write_document(&mut tx,&format!("message_meta:{rid}"),&json!({"author_id":run["requester_user_id"].as_str().unwrap_or(self.current_user_id()),"context_eligible":false,"queued":false})).await?;
                        // A cached/compacted checkpoint must not retain an admitted
                        // message that never reached execution. Rebuild from eligible
                        // immutable interactions at the next active turn.
                        session["checkpoint_input"] = json!([]);
                        session["checkpoint_through"] = json!(0);
                        sqlx::query("DELETE FROM docs WHERE key=?")
                            .bind(format!("session_checkpoint:{sid}"))
                            .execute(&mut *tx)
                            .await?;
                    }
                    // Generation changes fence publication; retain uncertain effects for recovery.
                    let executing = run["pending"]["state"] == "executing"
                        || run["uncertain"] == true
                        || run["batch"].as_array().is_some_and(|batch| {
                            batch.iter().any(|item| {
                                item["state"] == "executing"
                                    || item["pending"]["state"] == "executing"
                                    || item["uncertain"] == true
                            })
                        });
                    run["status"] = json!(if executing { "stopped" } else { "cancelled" });
                    run["generation"] = json!(uuid::Uuid::new_v4().to_string());
                    run["run_revision"] = json!(run["run_revision"].as_u64().unwrap_or(0) + 1);
                    run["pending"]["decision"] = Value::Null;
                    if let Some(batch) = run["batch"].as_array_mut() {
                        for item in batch {
                            item["pending"]["decision"] = Value::Null;
                            item["pending"]["human_approved"] = json!(false);
                        }
                    }
                    run["error"] = json!("Agent deactivated");
                    self.write_document(&mut tx, &run_key, &run).await?;
                    self.index_run(&mut tx, &run).await?;
                }
                let tasks=sqlx::query("SELECT d.key,d.value FROM docs d JOIN background_task_index b ON d.key='background_task:'||b.id WHERE b.session_id=? AND b.status IN ('queued','running')").bind(sid).fetch_all(&mut *tx).await?;
                for row in tasks {
                    let task_key: String = row.get("key");
                    let mut task = self.unseal(&row.get::<Vec<u8>, _>("value"))?;
                    task["status"] = json!("cancelled");
                    task["revision"] = json!(task["revision"].as_u64().unwrap_or(0) + 1);
                    task["lease_until"] = json!(0);
                    sqlx::query(
                        "UPDATE background_task_index SET status='cancelled',revision=? WHERE id=?",
                    )
                    .bind(task["revision"].as_u64().unwrap() as i64)
                    .bind(task["id"].as_str().unwrap_or(""))
                    .execute(&mut *tx)
                    .await?;
                    sqlx::query("UPDATE docs SET value=? WHERE key=?")
                        .bind(self.seal(&task)?)
                        .bind(task_key)
                        .execute(&mut *tx)
                        .await?;
                }
                if let Some(raw) =
                    sqlx::query_scalar::<_, Vec<u8>>("SELECT value FROM docs WHERE key=?")
                        .bind(format!("manager_pending:{sid}"))
                        .fetch_optional(&mut *tx)
                        .await?
                {
                    let pointer = self.unseal(&raw)?;
                    if let Some(id) = pointer["id"].as_str() {
                        if let Some(raw) =
                            sqlx::query_scalar::<_, Vec<u8>>("SELECT value FROM docs WHERE key=?")
                                .bind(format!("manager_review:{id}"))
                                .fetch_optional(&mut *tx)
                                .await?
                        {
                            let mut review = self.unseal(&raw)?;
                            if review_outcome::undecided(&review) {
                                review_outcome::refused_in(self, &mut tx, sid, id, &review).await?;
                            }
                            review["status"] = json!("cancelled");
                            self.write_document(&mut tx,&format!("message_meta:{id}"),&json!({"author_id":review["message"]["author_id"],"context_eligible":false,"queued":false})).await?;
                            review["generation"] = json!(uuid::Uuid::new_v4().to_string());
                            self.write_document(&mut tx, &format!("manager_review:{id}"), &review)
                                .await?;
                        }
                    }
                    sqlx::query("DELETE FROM docs WHERE key=?")
                        .bind(format!("manager_pending:{sid}"))
                        .execute(&mut *tx)
                        .await?;
                }
            }
            self.write_document(&mut tx, &key, &session).await?;
            sqlx::query(
                "INSERT INTO events(session_id,kind,payload) VALUES(?,'participation_changed',?)",
            )
            .bind(sid)
            .bind(self.encode_user_record(&current)?)
            .execute(&mut *tx)
            .await?;
        }
        self.write_document(&mut tx, &receipt, &json!({"input":input,"result":current}))
            .await?;
        tx.commit().await?;
        self.context_cache
            .lock()
            .unwrap()
            .invalidate(&self.context_cache_key(sid));
        Ok(current)
    }

    async fn admit_shared_message_in(
        &self,
        docs: Vec<(String, Value)>,
        sid: &str,
        kind: &str,
        message: &Value,
    ) -> Result<Value> {
        let mut tx = self.pool.begin().await?;
        let result = self
            .admit_shared_message_on(&mut tx, docs, sid, kind, message)
            .await?;
        tx.commit().await?;
        self.context_cache
            .lock()
            .unwrap()
            .invalidate(&self.context_cache_key(sid));
        Ok(result)
    }

    async fn admit_shared_message_on(
        &self,
        tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
        mut docs: Vec<(String, Value)>,
        sid: &str,
        kind: &str,
        message: &Value,
    ) -> Result<Value> {
        sqlx::query("UPDATE docs SET key=key WHERE key=?")
            .bind(format!("session:{sid}"))
            .execute(&mut **tx)
            .await?;
        self.require_active_session(tx, sid).await?;
        let raw: Vec<u8> = sqlx::query_scalar("SELECT value FROM docs WHERE key=?")
            .bind(format!("session:{sid}"))
            .fetch_one(&mut **tx)
            .await?;
        let mut session = self.unseal(&raw)?;
        let current = state(&session);
        let rid = message["run_id"]
            .as_str()
            .ok_or_else(|| anyhow!("Message id missing"))?;
        let receipts: Vec<_> = docs
            .iter()
            .filter(|(k, _)| k.starts_with("receipt:message:") || k.starts_with("receipt:module:"))
            .collect();
        for (key, input) in &receipts {
            if let Some(raw) =
                sqlx::query_scalar::<_, Vec<u8>>("SELECT value FROM docs WHERE key=?")
                    .bind(key)
                    .fetch_optional(&mut **tx)
                    .await?
            {
                let saved = self.unseal(&raw)?;
                if saved["digest"] != input["digest"] {
                    return Err(anyhow!("Identifier reused"));
                }
                return Ok(saved["result"].clone());
            }
        }
        if message["participation_generation"]
            .as_u64()
            .is_some_and(|generation| generation != current["generation"].as_u64().unwrap_or(0))
        {
            return Err(anyhow!("Participation revision changed"));
        }
        // PANEL ANSWER (admission-lock design G5): an answered panel written with this
        // message is checked again under this transaction's write lock. If anything changed it
        // since the admission read it (another answer, the loop redrawing it), the answer is
        // refused instead of overwriting that change.
        let panels = format!("base_component:{sid}:");
        for (key, answered) in docs.iter().filter(|(key, _)| key.starts_with(&panels)) {
            let stored = sqlx::query_scalar::<_, Vec<u8>>("SELECT value FROM docs WHERE key=?")
                .bind(key)
                .fetch_optional(&mut **tx)
                .await?
                .ok_or_else(|| anyhow!("Panel not found"))?;
            let stored = self.unseal(&stored)?;
            if stored["artifact"]["lifecycle"]["user_state"].is_string() {
                return Err(anyhow!("Panel already answered"));
            }
            let answered_from = answered["revision"]
                .as_u64()
                .and_then(|revision| revision.checked_sub(1));
            if answered_from.is_none() || stored["revision"].as_u64() != answered_from {
                return Err(anyhow!("Panel changed; reload it before answering"));
            }
        }
        let eligible = kind != "human_message" && current["active"] == true;
        let count:i64=sqlx::query_scalar("SELECT COUNT(*) FROM run_index WHERE session_id=? AND status NOT IN ('completed','cancelled','failed','parked')").bind(sid).fetch_one(&mut **tx).await?;
        let review: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM docs WHERE key=?")
            .bind(format!("manager_pending:{sid}"))
            .fetch_one(&mut **tx)
            .await?;
        let queued = eligible
            && (count > 0
                || review > 0
                || session["message_queue"]
                    .as_array()
                    .is_some_and(|q| !q.is_empty()));
        let mut result = receipts
            .first()
            .map(|(_, r)| r["result"].clone())
            .unwrap_or_else(|| json!({"run_id":rid}));
        if queued || !eligible {
            result["run_id"] = Value::Null;
            result["review_id"] = Value::Null;
            result["queued"] = json!(queued);
            result["agent_active"] = current["active"].clone();
        }
        // Typed in a direct chat (docs/outside-agents.md): it waits for the outside agent's next
        // answer, and an answered form ends the request that asked for it.
        let to_outside_agent = message["to_outside_agent"] == true;
        if to_outside_agent {
            webagent_person_requests::messages::typed_in(tx, sid, rid).await?;
        }
        // The person's answer to a form of an outside agent's run: the run that reads it goes on
        // for that agent, also when it first waits for its turn or its review.
        let form = docs
            .iter()
            .find_map(|(_, document)| requests::answered_form(document));
        // A message that is reviewed first settles the form and becomes a request only when it is
        // accepted (`review_outcome`).
        let reviewed = eligible
            && !to_outside_agent
            && docs
                .iter()
                .any(|(key, _)| key.starts_with("manager_review:"));
        if let Some(row) = &form {
            let outside = requests::outside_of(tx, self, row).await?;
            let ended = if reviewed {
                outside.is_some()
            } else {
                requests::form_answered_in(tx, self, row).await?
            };
            if ended && eligible && !to_outside_agent {
                for (key, record) in &mut docs {
                    if key.starts_with("run:") {
                        record["outside"] = json!(outside);
                    } else if key.starts_with("manager_review:") {
                        record["run"]["outside"] = json!(outside);
                    }
                }
                if !reviewed {
                    requests::resumed_in(tx, row, rid).await?;
                }
            }
        }
        let automated = crate::store::started_by_automation(&docs);
        let mut retained = Vec::new();
        for (key, mut value) in docs {
            if key.starts_with("receipt:message:") || key.starts_with("receipt:module:") {
                value["result"] = result.clone();
                self.write_document(tx, &key, &value).await?;
            } else if key.starts_with("run:") || key.starts_with("manager_") {
                if eligible {
                    retained.push((key, value));
                }
            } else {
                self.write_document(tx, &key, &value).await?;
            }
        }
        self.write_document(tx,&format!("message_meta:{rid}"),&message_meta(message, json!({"author_id":message["author_id"],"message_kind":message["message_kind"],"context_eligible":eligible,"queued":queued}))).await?;
        self.insert_chat(tx, sid, rid, "user", &message["content"])
            .await?;
        // A participant's or another session's message is a request; a notice is not, nor is a
        // message no model of this app reads.
        if !message["platform_notice"].is_object() && !to_outside_agent && !reviewed {
            let text = message["content"]
                .as_str()
                .map_or_else(|| message["content"].to_string(), str::to_owned);
            self.record_message_request(tx, sid, &format!("user:{rid}"), &text, automated)
                .await?;
        }
        // Anyone but the owner who writes here keeps the chat a shared one after they leave.
        let wrote = chat_people::set_wrote(
            &mut session,
            self.current_user_id(),
            message["author_id"].as_str().unwrap_or_default(),
        );
        if wrote && !queued {
            self.write_document(tx, &format!("session:{sid}"), &session)
                .await?;
        }
        if queued {
            let queue = session
                .as_object_mut()
                .unwrap()
                .entry("message_queue")
                .or_insert(json!([]))
                .as_array_mut()
                .ok_or_else(|| anyhow!("Malformed message queue"))?;
            if queue.len() >= 256 {
                return Err(anyhow!("Message queue is full"));
            }
            queue.push(json!({"docs":retained,"message":message,"kind":kind,"generation":current["generation"].as_u64().unwrap_or(0)}));
            session["queue_revision"] = json!(session["queue_revision"].as_u64().unwrap_or(0) + 1);
            self.write_document(tx, &format!("session:{sid}"), &session)
                .await?;
            self.write_document(tx, &format!("{QUEUED}{sid}"), &json!({}))
                .await?;
        } else if eligible {
            self.activate_message(tx, sid, kind, message, retained, &current)
                .await?;
        }
        Ok(result)
    }
    async fn activate_message(
        &self,
        tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
        sid: &str,
        kind: &str,
        message: &Value,
        docs: Vec<(String, Value)>,
        current: &Value,
    ) -> Result<()> {
        if let Some((_, run)) = docs.iter().find(|(key, _)| key.starts_with("run:")) {
            self.reserve_requester_run(run).await?;
        } else if let Some((_, review)) = docs
            .iter()
            .find(|(key, _)| key.starts_with("manager_review:"))
        {
            self.reserve_requester_run(&review["run"]).await?;
        }
        #[cfg(any(test, feature = "test-support"))]
        if FAIL_AFTER_RESERVE.lock().unwrap().remove(sid) {
            return Err(anyhow!("Injected failure after the slot reserve"));
        }
        let rid = message["run_id"]
            .as_str()
            .ok_or_else(|| anyhow!("Message id missing"))?;
        for (key, mut value) in docs {
            if key.starts_with("run:") {
                value["participation_generation"] = current["generation"].clone();
                value["run_revision"] = json!(1);
                self.write_document(tx, &key, &value).await?;
                self.index_run(tx, &value).await?;
            } else {
                if key.starts_with("manager_review:") {
                    value["run"]["participation_generation"] = current["generation"].clone();
                }
                self.write_document(tx, &key, &value).await?;
            }
        }
        self.write_document(
            tx,
            &format!("message_meta:{rid}"),
            // A message under review stays unreadable to models and tools until it is accepted.
            &message_meta(message, json!({"author_id":message["author_id"],"context_eligible":kind == "message","queued":false})),
        )
        .await?;
        if kind == "message" {
            self.begin_session_naming(tx, sid, rid, message).await?;
            self.insert_interaction(tx,sid,rid,"user",&json!({"role":"user","content":message["context_content"].as_str().or_else(||message["content"].as_str()).unwrap_or(""),"author_id":message["author_id"]})).await?;
            sqlx::query("INSERT INTO loop_commands(command_id,run_id,schema_version,kind,payload,created_at) VALUES(?,?,1,'message',?,strftime('%s','now'))").bind(format!("shared:{rid}")).bind(rid).bind(self.encode_user_record(&json!({"schema_version":1,"run_id":rid,"kind":"message","status":"queued"}))?).execute(&mut **tx).await?;
        }
        Ok(())
    }
    /// Sessions holding queued messages. The scheduler drains every busy account on each
    /// pass, so it reads only sessions with a [`QUEUED`] marker instead of decoding them all;
    /// the first pass for an account in this process reads every session once and marks the
    /// ones whose queue predates markers.
    async fn queued_sessions(&self) -> Result<Vec<String>> {
        let account = (self.root.clone(), self.user_id.clone());
        let scanned = SCANNED
            .lock()
            .unwrap()
            .get_or_insert_with(Default::default)
            .contains(&account);
        if !scanned {
            for session in self.list("session:").await? {
                if let Some(sid) = session["id"].as_str() {
                    if session["message_queue"]
                        .as_array()
                        .is_some_and(|q| !q.is_empty())
                    {
                        self.put(&format!("{QUEUED}{sid}"), &json!({})).await?;
                    }
                }
            }
            SCANNED
                .lock()
                .unwrap()
                .get_or_insert_with(Default::default)
                .insert(account);
        }
        Ok(sqlx::query_scalar(
            "SELECT substr(key, length(?) + 1) FROM docs WHERE key > ? AND key < ? ORDER BY key",
        )
        .bind(QUEUED)
        .bind(QUEUED)
        .bind(QUEUED_END)
        .fetch_all(&self.pool)
        .await?)
    }

    /// Whether the scheduler's follow-up tick or message-queue drain may have work in this
    /// account, from key presence only (no decrypt): a queued-message marker, a follow-up
    /// ledger or a staged background notice. An account whose sessions this process has not
    /// yet scanned for queues older than markers counts as having work, so that scan still
    /// runs. Ledgers are kept after their entries finish, so an account that ever had one
    /// stays visited.
    async fn dispatch_work_pending(&self) -> Result<bool> {
        let scanned = SCANNED
            .lock()
            .unwrap()
            .get_or_insert_with(Default::default)
            .contains(&(self.root.clone(), self.user_id.clone()));
        if !scanned {
            return Ok(true);
        }
        Ok(sqlx::query_scalar(
            "SELECT EXISTS(SELECT 1 FROM docs WHERE (key>? AND key<?) OR (key>=? AND key<?) OR (key>=? AND key<?))",
        )
        .bind(QUEUED)
        .bind(QUEUED_END)
        .bind(webagent_chat::followup::LEDGER_PREFIX)
        .bind(webagent_chat::followup::LEDGER_END)
        .bind(webagent_chat::messaging::NOTICE_PREFIX)
        .bind(webagent_chat::messaging::NOTICE_END)
        .fetch_one(&self.pool)
        .await?)
    }

    async fn unmark_queue(
        &self,
        tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
        sid: &str,
    ) -> Result<()> {
        sqlx::query("DELETE FROM docs WHERE key=?")
            .bind(format!("{QUEUED}{sid}"))
            .execute(&mut **tx)
            .await?;
        Ok(())
    }
    async fn drop_queued(
        &self,
        tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
        sid: &str,
        session: &mut Value,
        keep: impl Fn(&Value) -> bool + Send,
    ) -> Result<usize> {
        let Some(queue) = session
            .get_mut("message_queue")
            .and_then(Value::as_array_mut)
        else {
            return Ok(0);
        };
        let (kept, dropped): (Vec<Value>, Vec<Value>) =
            std::mem::take(queue).into_iter().partition(keep);
        let empty = kept.is_empty();
        *queue = kept;
        if dropped.is_empty() {
            return Ok(0);
        }
        for item in &dropped {
            let Some(rid) = item["message"]["run_id"].as_str() else {
                continue;
            };
            for pair in item["docs"].as_array().into_iter().flatten() {
                if pair[0]
                    .as_str()
                    .is_some_and(|key| key.starts_with("manager_review:"))
                {
                    review_outcome::refused_in(self, tx, sid, rid, &pair[1]).await?;
                }
            }
            self.write_document(tx, &format!("message_meta:{rid}"), &message_meta(&item["message"], json!({"author_id":item["message"]["author_id"],"context_eligible":false,"queued":false}))).await?;
        }
        session["queue_revision"] = json!(session["queue_revision"].as_u64().unwrap_or(0) + 1);
        if empty {
            self.unmark_queue(tx, sid).await?;
        }
        Ok(dropped.len())
    }
    async fn model_message_allowed(&self, sid: &str, rid: &str) -> Result<bool> {
        Ok(readable_meta(self, sid, rid).await?.is_some())
    }
    async fn model_chat_page(&self, sid: &str, after: i64, limit: i64) -> Result<Value> {
        let mut page = self.chat_page(sid, after, limit).await?;
        // With others in the chat each message names its writer, as the live context does.
        let shared = self
            .get(&format!("session:{sid}"))
            .await?
            .filter(chat_people::others_involved);
        if let Some(rows) = page["messages"].as_array_mut() {
            for row in rows.iter_mut() {
                let rid = row["run_id"].as_str().unwrap_or("");
                // Run-status notices are for people reading the transcript, never the agent.
                let meta = if row["role"] == "notice" {
                    None
                } else {
                    readable_meta(self, sid, rid).await?
                };
                let Some(meta) = meta else {
                    // Preserve cursor progression without disclosing excluded text.
                    row["content"] = Value::Null;
                    row["role"] = json!("excluded");
                    continue;
                };
                // A background report is the app's, not a person's: no line, and none imitated.
                let report = meta["platform_notice"].is_object();
                if let (true, true, Some(text)) =
                    (report, shared.is_some(), row["content"].as_str())
                {
                    row["content"] = json!(speakers::neutralise(text));
                } else if let Some(session) = shared.as_ref().filter(|_| row["role"] == "user") {
                    let author = meta["author_id"].as_str().unwrap_or(self.current_user_id());
                    if let (Some((name, role)), Some(text)) = (
                        chat_people::speaker(session, author),
                        row["content"].as_str(),
                    ) {
                        let labelled = speakers::label(text, name, role);
                        row["written_by"] = json!(speakers::line(name, role));
                        row["content"] = json!(labelled);
                    }
                }
            }
        }
        Ok(page)
    }
    async fn model_search_hit_allowed(&self, hit: &Value) -> Result<bool> {
        let Some(seq) = hit["seq"].as_i64() else {
            return Ok(true);
        };
        let sid = hit["session_id"]
            .as_str()
            .ok_or_else(|| anyhow!("Search session missing"))?;
        let row: Option<(String, String)> =
            sqlx::query_as("SELECT run_id,role FROM chat WHERE seq=? AND session_id=?")
                .bind(seq)
                .bind(sid)
                .fetch_optional(&self.pool)
                .await?;
        let Some((rid, role)) = row else {
            return Ok(false);
        };
        if role == "notice" {
            return Ok(false);
        }
        self.model_message_allowed(sid, &rid).await
    }
    async fn participation_state(&self, sid: &str) -> Result<Value> {
        Ok(state(
            &self
                .get(&format!("session:{sid}"))
                .await?
                .ok_or_else(|| anyhow!("Session not found"))?,
        ))
    }
    async fn participation_allows_run(&self, run: &Value) -> Result<bool> {
        let current = self
            .participation_state(
                run["session_id"]
                    .as_str()
                    .ok_or_else(|| anyhow!("Run session missing"))?,
            )
            .await?;
        Ok(current["active"] == true
            && current["generation"].as_u64().unwrap_or(0)
                == run["participation_generation"].as_u64().unwrap_or(0))
    }
    async fn require_participation(
        &self,
        tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
        run: &Value,
    ) -> Result<()> {
        webagent_chat::shared::require_participation_in(self, tx, run).await
    }
    /// Admit one message in the chat owner's account database. A database error from it is
    /// logged with that database kind and returned unchanged (long chat fault, 12-02: two
    /// sends failed with "database is locked" after the 5 s busy timeout, and the log did not
    /// say which database).
    async fn admit_shared_message(
        &self,
        docs: Vec<(String, Value)>,
        sid: &str,
        kind: &str,
        message: &Value,
    ) -> Result<Value> {
        self.admit_shared_message_in(docs, sid, kind, message)
            .await
            .inspect_err(note_admission_database_error)
    }
    /// Returns whether any session had queued messages (work the pass found).
    async fn drain_message_queues(&self) -> Result<bool> {
        let sessions = self.queued_sessions().await?;
        let found = !sessions.is_empty();
        for sid in sessions {
            let sid = sid.as_str();
            let mut tx = self.pool.begin().await?;
            sqlx::query("UPDATE docs SET key=key WHERE key=?")
                .bind(format!("session:{sid}"))
                .execute(&mut *tx)
                .await?;
            let raw: Option<Vec<u8>> = sqlx::query_scalar("SELECT value FROM docs WHERE key=?")
                .bind(format!("session:{sid}"))
                .fetch_optional(&mut *tx)
                .await?;
            let Some(raw) = raw else {
                // The session was deleted with its queue.
                self.unmark_queue(&mut tx, sid).await?;
                tx.commit().await?;
                continue;
            };
            let mut latest = self.unseal(&raw)?;
            if !latest["message_queue"]
                .as_array()
                .is_some_and(|q| !q.is_empty())
            {
                self.unmark_queue(&mut tx, sid).await?;
                tx.commit().await?;
                continue;
            }
            let current = state(&latest);
            if current["active"] != true {
                continue;
            }
            let count:i64=sqlx::query_scalar("SELECT COUNT(*) FROM run_index WHERE session_id=? AND status NOT IN ('completed','cancelled','failed','parked')").bind(sid).fetch_one(&mut *tx).await?;
            let pending: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM docs WHERE key=?")
                .bind(format!("manager_pending:{sid}"))
                .fetch_one(&mut *tx)
                .await?;
            let legacy = self.queue_read_tx(&mut tx, sid).await?;
            let legacy_pending = legacy["held"] == true
                || legacy["entries"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .any(|entry| {
                        matches!(
                            entry["status"].as_str(),
                            Some("pending" | "reviewing" | "held")
                        )
                    });
            if count > 0 || pending > 0 || legacy_pending {
                continue;
            }
            let queue = latest["message_queue"]
                .as_array_mut()
                .ok_or_else(|| anyhow!("Malformed queue"))?;
            if queue.is_empty() {
                continue;
            }
            let item = queue.remove(0);
            if queue.is_empty() {
                self.unmark_queue(&mut tx, sid).await?;
            }
            if item["generation"].as_u64().unwrap_or(0)
                == current["generation"].as_u64().unwrap_or(0)
            {
                let docs: Vec<(String, Value)> = serde_json::from_value(item["docs"].clone())?;
                let activation = self
                    .activate_message(
                        &mut tx,
                        sid,
                        item["kind"].as_str().unwrap_or("message"),
                        &item["message"],
                        docs,
                        &current,
                    )
                    .await;
                if activation
                    .as_ref()
                    .is_err_and(webagent_storage_host::requester_quota::limit_refusal)
                {
                    continue;
                }
                activation?;
            }
            latest["queue_revision"] = json!(latest["queue_revision"].as_u64().unwrap_or(0) + 1);
            self.write_document(&mut tx, &format!("session:{sid}"), &latest)
                .await?;
            tx.commit().await?;
            self.context_cache
                .lock()
                .unwrap()
                .invalidate(&self.context_cache_key(sid));
        }
        Ok(found)
    }
}

/// Accounts (data root, user) whose sessions this process has scanned once for queues that
/// predate [`QUEUED`] markers.
static SCANNED: std::sync::Mutex<Option<std::collections::HashSet<(std::path::PathBuf, String)>>> =
    std::sync::Mutex::new(None);

/// Marker key prefix for a session with queued messages; the value is empty.
pub const QUEUED: &str = "message_queued:";
/// The first key after every [`QUEUED`] key (`;` follows `:`).
pub const QUEUED_END: &str = "message_queued;";
