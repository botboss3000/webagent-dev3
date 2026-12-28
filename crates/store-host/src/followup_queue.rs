//! Durable encrypted followups, serialized against publication in the user file.
use super::{anyhow, json, Result, Store, Value};
use crate::session::SessionMessagingStoreExt;
use crate::StoreExt;
use crate::{review_late, review_outcome};
use sqlx::Row;
#[cfg(any(test, feature = "test-support"))]
use webagent_access_host_storage::AccountsInit;
use webagent_chat::followup::{joins, next_run, outside_mark};
use webagent_chat_host_storage::TaskListStore;
use webagent_person_requests::requests;
/// Store methods of this file as a root-local extension trait (root split S1): the root's
/// `Store` can become a plain alias of the storage handle once no inherent impl remains.
#[allow(async_fn_in_trait)]
pub trait FollowupQueueStoreExt {
    async fn legacy_followup_fence(
        &self,
        t: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
        sid: &str,
        template: &Value,
    ) -> Result<()>;
    async fn legacy_message_meta(
        &self,
        t: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
        entry: &Value,
        eligible: bool,
    ) -> Result<()>;
    async fn queue_read_tx(
        &self,
        t: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
        s: &str,
    ) -> Result<Value>;
    async fn queue_write_tx(
        &self,
        t: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
        q: &mut Value,
    ) -> Result<()>;
    async fn cancel_session_followups(
        &self,
        t: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
        s: &str,
    ) -> Result<()>;
    async fn queue_reserve(
        &self,
        t: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
        s: &str,
    ) -> Result<()>;
    async fn followup_last_run(&self, s: &str) -> Result<Option<Value>>;
    async fn followup_revision(&self, s: &str) -> Result<[Option<i64>; 2]>;
    async fn followup_choice(
        &self,
        s: &str,
        id: Option<&str>,
        expected: u64,
        request: &str,
        body: &Value,
    ) -> Result<Value>;
    async fn followup_review_cas(
        &self,
        s: &str,
        id: &str,
        expected: u64,
        status: &str,
        review: Option<&Value>,
    ) -> Result<bool>;
    async fn followup_hold(&self, s: &str, reason: &str) -> Result<()>;
    async fn followup_release_hold(&self, s: &str, reason: &str) -> Result<()>;
    async fn followup_publication_guard(
        &self,
        t: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
        s: &str,
    ) -> Result<()>;
    async fn followup_lease_guard(
        &self,
        t: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
        run: &Value,
        previous: &Value,
    ) -> Result<()>;
    async fn followup_consume(&self, s: &str, choice: &str, run: &mut Value) -> Result<bool>;
    async fn followup_queue(&self, s: &str) -> Result<Value>;
    async fn followup_submit(
        &self,
        s: &str,
        e: Value,
        docs: Vec<(String, Value)>,
        request: &str,
        digest: &str,
        result: &Value,
    ) -> Result<Value>;
}
impl FollowupQueueStoreExt for Store {
    async fn legacy_followup_fence(
        &self,
        t: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
        sid: &str,
        template: &Value,
    ) -> Result<()> {
        webagent_chat::followup::legacy_followup_fence(
            self,
            self.current_user_id(),
            t,
            sid,
            template,
        )
        .await
    }
    async fn legacy_message_meta(
        &self,
        t: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
        entry: &Value,
        eligible: bool,
    ) -> Result<()> {
        let (key, meta) = webagent_chat::followup::legacy_message_meta_doc(
            self.current_user_id(),
            entry,
            eligible,
        )?;
        self.write_document(t, &key, &meta).await
    }
    async fn queue_read_tx(
        &self,
        t: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
        s: &str,
    ) -> Result<Value> {
        webagent_chat::followup::queue_read_tx(self, t, s).await
    }
    async fn queue_write_tx(
        &self,
        t: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
        q: &mut Value,
    ) -> Result<()> {
        webagent_chat::followup::queue_write_tx(self, t, q).await?;
        // The ledger's `dispatch_work` row, in the same transaction: due while the ledger has
        // anything for the scheduler's follow-up tick (the tick's own idle rule), gone when not.
        let key = format!(
            "{}{}",
            webagent_chat::followup::LEDGER_PREFIX,
            q["session_id"].as_str().unwrap_or("")
        );
        webagent_storage::dispatch_work::set_ledger(
            t,
            &key,
            !webagent_chat::followup::idle_ledger(q),
        )
        .await
    }
    /// Called inside the session lifecycle transaction, including repeated archive.
    async fn cancel_session_followups(
        &self,
        t: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
        s: &str,
    ) -> Result<()> {
        let exists: i64 = sqlx::query_scalar("SELECT count(*) FROM docs WHERE key=?")
            .bind(format!("followup_queue:{s}"))
            .fetch_one(&mut **t)
            .await?;
        if exists == 0 {
            return Ok(());
        }
        let mut q = self.queue_read_tx(t, s).await?;
        let mut changed = q["held"] == true || !q["reason"].is_null();
        for e in q["entries"]
            .as_array_mut()
            .ok_or_else(|| anyhow!("Invalid follow-up queue"))?
        {
            if matches!(e["status"].as_str(), Some("pending" | "reviewing" | "held")) {
                if review_outcome::undecided(&e["review"]) {
                    let id = e["id"]
                        .as_str()
                        .ok_or_else(|| anyhow!("Invalid follow-up record"))?;
                    review_outcome::refused_in(self, t, s, id, &e["review"]).await?;
                }
                self.legacy_message_meta(t, e, false).await?;
                e["status"] = json!("cancelled");
                e["choice"] = json!("cancel");
                e["revision"] = json!(e["revision"]
                    .as_u64()
                    .ok_or_else(|| anyhow!("Invalid follow-up revision"))?
                    .checked_add(1)
                    .ok_or_else(|| anyhow!("Queue entry revision exhausted"))?);
                e["review_status"] = json!("cancelled");
                changed = true;
            }
        }
        if changed {
            q["held"] = json!(false);
            q["reason"] = Value::Null;
            self.queue_write_tx(t, &mut q).await?;
        }
        Ok(())
    }
    async fn queue_reserve(
        &self,
        t: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
        s: &str,
    ) -> Result<()> {
        webagent_chat::followup::queue_reserve(self, t, s).await
    }
    async fn followup_last_run(&self, s: &str) -> Result<Option<Value>> {
        let id: Option<String> = sqlx::query_scalar(
            "SELECT id FROM run_index WHERE session_id=? ORDER BY enqueue_seq DESC LIMIT 1",
        )
        .bind(s)
        .fetch_optional(&self.pool)
        .await?;
        match id {
            Some(id) => self.get(&format!("run:{id}")).await,
            None => Ok(None),
        }
    }
    /// Plain integers that change whenever the session's follow-up queue changes, read
    /// without decrypting it: the newest `queue_updated` event (every queue write adds one,
    /// `seq` never repeats) and the queue record's row (deleting the record clears it).
    async fn followup_revision(&self, s: &str) -> Result<[Option<i64>; 2]> {
        let (event, row): (Option<i64>, Option<i64>) = sqlx::query_as(
            "SELECT (SELECT MAX(seq) FROM events WHERE session_id=? AND kind='queue_updated'),
                    (SELECT rowid FROM docs WHERE key=?)",
        )
        .bind(s)
        .bind(format!("followup_queue:{s}"))
        .fetch_one(&self.pool)
        .await?;
        Ok([event, row])
    }

    async fn followup_choice(
        &self,
        s: &str,
        id: Option<&str>,
        expected: u64,
        request: &str,
        body: &Value,
    ) -> Result<Value> {
        let mut t = self.pool.begin().await?;
        self.queue_reserve(&mut t, s).await?;
        let key = format!("receipt:queue:{s}:{request}");
        if let Some(raw) = sqlx::query_scalar::<_, Vec<u8>>("SELECT value FROM docs WHERE key=?")
            .bind(&key)
            .fetch_optional(&mut *t)
            .await?
        {
            let v = self.unseal(&raw)?;
            if v["digest"] != webagent_configuration::digest(body) {
                return Err(anyhow!("Queue request identifier reused"));
            }
            return Ok(v["result"].clone());
        }
        let mut q = self.queue_read_tx(&mut t, s).await?;
        if let Some(id) = id {
            let e = q["entries"]
                .as_array_mut()
                .ok_or_else(|| anyhow!("Invalid follow-up queue"))?
                .iter_mut()
                .find(|e| e["id"] == id)
                .ok_or_else(|| anyhow!("Queued message not found"))?;
            if e["revision"].as_u64().unwrap_or(0) != expected {
                return Err(anyhow!("Queue revision changed"));
            }
            if !matches!(e["status"].as_str(), Some("pending" | "reviewing" | "held")) {
                return Err(anyhow!("Message delivery already claimed"));
            }
            match body["choice"].as_str() {
                Some("cancel") => {
                    if e["agent_message"].is_object() {
                        e["messaging_route"] = Value::Null;
                    }
                    e["choice"] = json!("cancel");
                    if review_outcome::undecided(&e["review"]) {
                        review_outcome::refused_in(self, &mut t, s, id, &e["review"]).await?;
                    }
                    self.legacy_message_meta(&mut t, e, false).await?;
                    e["status"] = json!("cancelled");
                }
                // "Send now" keeps the steer and asks the run to take it immediately.
                Some("now") => {
                    if e["status"] != "pending" || e["review_status"] != "acceptable" {
                        return Err(anyhow!("Message is not ready to send"));
                    }
                    e["send_now"] = json!(true);
                }
                _ => return Err(anyhow!("Invalid delivery choice")),
            }
            e["revision"] = json!(expected + 1);
        } else {
            if q["revision"].as_u64().unwrap_or(0) != expected {
                return Err(anyhow!("Queue revision changed"));
            }
            let busy:i64=sqlx::query_scalar("SELECT count(*) FROM run_index WHERE session_id=? AND status NOT IN ('completed','cancelled','failed','parked')").bind(s).fetch_one(&mut *t).await?;
            if busy != 0 {
                return Err(anyhow!("Resolve existing work before resuming queue"));
            }
            q["held"] = json!(false);
            q["reason"] = Value::Null;
            let last: Option<String> = sqlx::query_scalar(
                "SELECT id FROM run_index WHERE session_id=? ORDER BY enqueue_seq DESC LIMIT 1",
            )
            .bind(s)
            .fetch_optional(&mut *t)
            .await?;
            q["resumed_after_run_id"] = json!(last);
            for e in q["entries"]
                .as_array_mut()
                .ok_or_else(|| anyhow!("Invalid follow-up queue"))?
            {
                if e["status"] == "held" && e["review_status"] == "acceptable" {
                    e["status"] = json!("pending");
                }
            }
        }
        self.queue_write_tx(&mut t, &mut q).await?;
        let result = webagent_chat::followup::public(&q);
        self.write_document(
            &mut t,
            &key,
            &json!({"digest":webagent_configuration::digest(body),"result":result}),
        )
        .await?;
        t.commit().await?;
        Ok(result)
    }
    async fn followup_review_cas(
        &self,
        s: &str,
        id: &str,
        expected: u64,
        status: &str,
        review: Option<&Value>,
    ) -> Result<bool> {
        let mut t = self.pool.begin().await?;
        self.queue_reserve(&mut t, s).await?;
        let mut q = self.queue_read_tx(&mut t, s).await?;
        let Some(e) = q["entries"]
            .as_array_mut()
            .ok_or_else(|| anyhow!("Invalid follow-up queue"))?
            .iter_mut()
            .find(|e| e["id"] == id)
        else {
            return Ok(false);
        };
        if e["revision"].as_u64().unwrap_or(0) != expected
            || matches!(
                e["status"].as_str(),
                Some("cancelled" | "delivered" | "rejected")
            )
        {
            return Ok(false);
        }
        if self
            .legacy_followup_fence(&mut t, s, &e["template"])
            .await
            .is_err()
        {
            return Ok(false);
        }
        e["revision"] = json!(expected + 1);
        e["status"] = json!(status);
        if let Some(r) = review {
            let undecided = review_outcome::undecided(&e["review"]);
            e["review"] = r.clone();
            e["review_status"] = r["status"].clone();
            match r["status"].as_str() {
                Some("acceptable") if undecided => {
                    let automated = e["agent_message"].is_object()
                        || webagent_chat::followup::through_outside(e);
                    let row = review_outcome::accepted_in(
                        self,
                        &mut t,
                        s,
                        id,
                        &e["content"],
                        automated,
                        r,
                    )
                    .await?;
                    if let Some(row) = row {
                        e["request_rows"] = json!([row]);
                    }
                }
                Some("unacceptable" | "review_error") if undecided => {
                    review_outcome::refused_in(self, &mut t, s, id, r).await?;
                    self.stage_refused_notice(&mut t, s, e).await?;
                }
                _ => {}
            }
        }
        self.queue_write_tx(&mut t, &mut q).await?;
        t.commit().await?;
        Ok(true)
    }
    async fn followup_hold(&self, s: &str, reason: &str) -> Result<()> {
        let mut t = self.pool.begin().await?;
        self.queue_reserve(&mut t, s).await?;
        let mut q = self.queue_read_tx(&mut t, s).await?;
        if q["held"] == true && q["reason"] == reason {
            return Ok(());
        }
        q["held"] = json!(true);
        q["reason"] = json!(reason);
        self.queue_write_tx(&mut t, &mut q).await?;
        t.commit().await?;
        Ok(())
    }
    /// Lift a hold only if `reason` still explains it; a later, different hold stays.
    async fn followup_release_hold(&self, s: &str, reason: &str) -> Result<()> {
        let mut t = self.pool.begin().await?;
        self.queue_reserve(&mut t, s).await?;
        let mut q = self.queue_read_tx(&mut t, s).await?;
        if q["held"] != true || q["reason"] != reason {
            return Ok(());
        }
        q["held"] = json!(false);
        q["reason"] = Value::Null;
        self.queue_write_tx(&mut t, &mut q).await?;
        t.commit().await?;
        Ok(())
    }
    async fn followup_publication_guard(
        &self,
        t: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
        s: &str,
    ) -> Result<()> {
        sqlx::query("UPDATE docs SET key=key WHERE key=?")
            .bind(format!("session:{s}"))
            .execute(&mut **t)
            .await?;
        let q = self.queue_read_tx(t, s).await?;
        if q["entries"]
            .as_array()
            .ok_or_else(|| anyhow!("Invalid follow-up queue"))?
            .iter()
            .any(joins)
        {
            return Err(anyhow!("Pending followup prevents terminal publication"));
        }
        Ok(())
    }
    async fn followup_lease_guard(
        &self,
        t: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
        run: &Value,
        previous: &Value,
    ) -> Result<()> {
        if previous["lease_epoch"] != run["lease_epoch"] {
            return Err(anyhow!("Run lease changed"));
        }
        if previous["status"] == "running" && previous["lease_epoch"].as_i64().unwrap_or(0) > 0 {
            let lease = sqlx::query(
                "SELECT lease_epoch,lease_owner,lease_expires_at FROM run_index WHERE id=?",
            )
            .bind(
                run["id"]
                    .as_str()
                    .ok_or_else(|| anyhow!("Invalid follow-up record"))?,
            )
            .fetch_one(&mut **t)
            .await?;
            let epoch: i64 = lease.get("lease_epoch");
            let owner: Option<String> = lease.get("lease_owner");
            let until: i64 = lease.get("lease_expires_at");
            let now = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)?
                .as_secs() as i64;
            if epoch != run["lease_epoch"].as_i64().unwrap_or(0)
                || owner.as_deref() != run["lease_owner"].as_str()
                || until < now
            {
                return Err(anyhow!("Run lease expired or changed"));
            }
        }
        Ok(())
    }
    async fn followup_consume(&self, s: &str, choice: &str, run: &mut Value) -> Result<bool> {
        let cleared = review_late::withhold_followups(self, s).await?;
        let _g = self.context_gate.write().await;
        let mut t = self.pool.begin().await?;
        self.queue_reserve(&mut t, s).await?;
        let mut q = self.queue_read_tx(&mut t, s).await?;
        // "steer" joins the claimed running run; "next_run" starts the given new run.
        if choice == "next_run" && q["held"] == true {
            return Ok(false);
        }
        let entries = q["entries"]
            .as_array()
            .ok_or_else(|| anyhow!("Invalid follow-up queue"))?;
        // A new run for an outside agent is made of the answers it waits for alone: what else
        // waits, such as a message the person typed, joins it at its next step.
        let picked = if choice == "steer" {
            entries.iter().filter(|e| joins(e)).cloned().collect()
        } else {
            next_run(entries)
        };
        // One queued since the look above is looked at in the next pass.
        let unseen = |e: &Value| {
            review_late::waits(e) && !e["id"].as_str().is_some_and(|id| cleared.contains(id))
        };
        if picked.is_empty() || picked.iter().any(unseen) {
            return Ok(false);
        }
        let rows: Vec<String> = picked
            .iter()
            .flat_map(|e| e["request_rows"].as_array().into_iter().flatten())
            .filter_map(|row| row.as_str().map(str::to_owned))
            .collect();
        if choice != "steer" {
            // Before the slot is reserved, which records whether the run is an outside agent's.
            let mut mark = outside_mark(&picked);
            if let Some(row) = rows.last().filter(|_| mark.is_null()) {
                mark = requests::outside_of(&mut t, self, row)
                    .await?
                    .unwrap_or_default();
            }
            if let Some(run) = run.as_object_mut() {
                run.remove("outside");
                if mark.is_object() {
                    run.insert("outside".into(), mark);
                }
            }
        }
        self.legacy_followup_fence(&mut t, s, run).await?;
        for entry in &picked {
            self.legacy_followup_fence(&mut t, s, &entry["template"])
                .await?;
            self.validate_agent_delivery_tx(&mut t, entry).await?;
        }

        // The preflight template must still belong to the actual first consumer;
        // a concurrent choice edit causes a fresh scheduler pass, never a wrong model.
        if choice != "steer"
            && picked[0]["template"].is_object()
            && run["selection_plan"] != picked[0]["template"]["selection_plan"]
        {
            return Ok(false);
        }
        if choice != "steer" {
            match self.reserve_requester_run(run).await {
                Ok(()) => {}
                Err(error) if webagent_storage_host::requester_quota::limit_refusal(&error) => {
                    return Ok(false)
                }
                Err(error) => return Err(error),
            }
        }
        let rid = run["id"]
            .as_str()
            .ok_or_else(|| anyhow!("Missing delivery run"))?
            .to_owned();
        let busy:i64=sqlx::query_scalar("SELECT count(*) FROM run_index WHERE session_id=? AND id!=? AND status NOT IN ('completed','cancelled','failed','parked')").bind(s).bind(&rid).fetch_one(&mut *t).await?;
        if choice == "next_run" && busy != 0 {
            return Ok(false);
        }
        // A user message that joins a running task is framed so the model answers it
        // instead of reading it as part of the work; notices carry their own framing.
        let text = picked
            .iter()
            .map(|e| {
                let content = e["context_content"].as_str().unwrap_or("");
                if choice == "steer" && e["platform_notice"].is_null() {
                    format!(
                        "[The user sent this message while you were working:]\n{content}\n\
                         [Answer or acknowledge it in your next reply, then continue the \
                         task if it still applies.]"
                    )
                } else {
                    content.to_owned()
                }
            })
            .collect::<Vec<_>>()
            .join("\n\n");
        let attachment_count = picked
            .iter()
            .map(|e| {
                e["attachments"]
                    .as_array()
                    .map(Vec::len)
                    .ok_or_else(|| anyhow!("Invalid follow-up queue"))
            })
            .sum::<Result<usize>>()?;
        // Queued batches use the session agent's effective chat-preferences.json, as upload admission does.
        let session: Vec<u8> = sqlx::query_scalar("SELECT value FROM docs WHERE key=?")
            .bind(format!("session:{s}"))
            .fetch_one(&mut *t)
            .await?;
        let agent = self.unseal(&session)?["agent_id"]
            .as_str()
            .unwrap_or("shared_default")
            .to_owned();
        let config = webagent_chat_host_storage::chat_config::effective_chat(
            self,
            std::path::Path::new(webagent_chat::configuration::LIVE_PREFERENCES),
            &agent,
        )
        .await?;
        let maximum =
            webagent_chat::configuration::parse_attachment_limits(&config)?.max_per_message;
        if text.len() > 65536 || maximum.is_some_and(|max| attachment_count > max) {
            q["held"] = json!(true);
            q["reason"]=json!("Combined queued input exceeds message or attachment limits; cancel messages to reduce it");
            self.queue_write_tx(&mut t, &mut q).await?;
            t.commit().await?;
            return Ok(false);
        }
        let item = json!({"role":"user","content":text});
        let mut next = run.clone();
        if picked
            .iter()
            .any(|e| e["agent_message"].is_object() || webagent_chat::followup::through_outside(e))
        {
            next["received_agent_message"] = json!(true);
        }
        // Auto-plus (docs/auto-plus.md): a message the person typed starts a task of its own;
        // a background notice or another agent's message continues the current one, also
        // when it starts a new run (which copies the current run, its typed mark included).
        let typed = picked
            .iter()
            .rev()
            .find(|e| webagent_chat::followup::typed(e));
        match typed {
            Some(entry) => next["auto_plus"]["typed_request"] = entry["id"].clone(),
            None if choice != "steer" => next["auto_plus"]["typed_request"] = Value::Null,
            None => {}
        }
        if choice != "steer" {
            if typed.is_some() {
                if let Some(map) = next.as_object_mut() {
                    map.remove("steps_root");
                }
            } else {
                carry_steps(self, &mut t, &mut q, &picked, &mut next).await?;
            }
        }
        if choice == "steer" {
            next["input"]
                .as_array_mut()
                .ok_or_else(|| anyhow!("Missing run input"))?
                .push(item.clone());
        }
        // What the run says from here on may answer a message nobody approved, so a later review
        // does not read it as approved conversation (`review_context`).
        if choice != "steer" {
            if let Some(map) = next.as_object_mut() {
                map.remove("read_unreviewed");
                // Said of the message the run before this one started with.
                map.remove("answered_through");
            }
        }
        if picked.iter().any(|e| e["review"]["not_reviewed"] == true) {
            next["read_unreviewed"] = json!(true);
        }
        let batch = uuid::Uuid::new_v4().to_string();
        next["followup_batch_id"] = json!(batch);
        if choice == "steer" {
            let raw: Vec<u8> = sqlx::query_scalar("SELECT value FROM docs WHERE key=?")
                .bind(format!("run:{rid}"))
                .fetch_one(&mut *t)
                .await?;
            let p = self.unseal(&raw)?;
            self.followup_lease_guard(&mut t, run, &p).await?;
            if p["generation"] != run["generation"]
                || p["run_revision"].as_u64().unwrap_or(0)
                    != run["run_revision"].as_u64().unwrap_or(0)
                || p["status"] != "running"
            {
                return Err(anyhow!("Run fence rejected steering"));
            }
        }
        next["run_revision"] = json!(next["run_revision"].as_u64().unwrap_or(0) + 1);
        next["attachments"] = json!(picked
            .iter()
            .flat_map(|e| e["attachments"].as_array().into_iter().flatten().cloned())
            .collect::<Vec<_>>());
        self.write_document(&mut t, &format!("run:{rid}"), &next)
            .await?;
        self.index_run(&mut t, &next).await?;
        self.insert_interaction(&mut t, s, &rid, &format!("followup:{batch}"), &item)
            .await?;
        for e in q["entries"]
            .as_array_mut()
            .ok_or_else(|| anyhow!("Invalid follow-up queue"))?
        {
            if picked.iter().any(|p| p["id"] == e["id"]) {
                self.legacy_message_meta(&mut t, e, true).await?;
                e["status"] = json!("delivered");
                e["consuming_run_id"] = json!(rid);
                e["batch_id"] = json!(batch);
                e["revision"] = json!(e["revision"].as_u64().unwrap_or(0) + 1);
            }
        }
        for row in &rows {
            requests::resumed_in(&mut t, row, &rid).await?;
        }
        self.queue_write_tx(&mut t, &mut q).await?;
        t.commit().await?;
        *run = next;
        self.context_cache
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .invalidate(&self.context_cache_key(s));
        Ok(true)
    }
    async fn followup_queue(&self, s: &str) -> Result<Value> {
        let mut t = self.pool.begin().await?;
        let q = self.queue_read_tx(&mut t, s).await?;
        t.commit().await?;
        Ok(q)
    }
    async fn followup_submit(
        &self,
        s: &str,
        mut e: Value,
        docs: Vec<(String, Value)>,
        request: &str,
        digest: &str,
        result: &Value,
    ) -> Result<Value> {
        let _g = self.context_gate.write().await;
        let mut t = self.pool.begin().await?;
        self.queue_reserve(&mut t, s).await?;
        let key = format!("receipt:message:{s}:{request}");
        if let Some(raw) = sqlx::query_scalar::<_, Vec<u8>>("SELECT value FROM docs WHERE key=?")
            .bind(&key)
            .fetch_optional(&mut *t)
            .await?
        {
            let v = self.unseal(&raw)?;
            if v["digest"] != digest {
                return Err(anyhow!("Message identifier reused with different input"));
            }
            return Ok(v["result"].clone());
        }
        self.legacy_followup_fence(&mut t, s, &e["template"])
            .await?;
        let mut q = self.queue_read_tx(&mut t, s).await?;
        if q["entries"]
            .as_array()
            .ok_or_else(|| anyhow!("Invalid follow-up queue"))?
            .iter()
            .filter(|e| {
                !matches!(
                    e["status"].as_str(),
                    Some("delivered" | "cancelled" | "rejected")
                )
            })
            .count()
            >= 256
        {
            return Err(anyhow!("Followup queue is full"));
        }
        // A message that is reviewed first settles the form and becomes a request only when it is
        // accepted (`followup_review_cas`).
        let reviewed = e["review"].is_object();
        for (k, v) in docs {
            if let Some(row) = requests::answered_form(&v).filter(|_| !reviewed) {
                if requests::form_answered_in(&mut t, self, &row).await? {
                    e["request_rows"] = json!([row]);
                }
            }
            self.write_document(&mut t, &k, &v).await?;
        }
        // A notice stored without a run (`delivered` from the start) waits for nothing.
        self.legacy_message_meta(&mut t, &e, e["status"] == "delivered")
            .await?;
        // A message the user sends while the agent works is a request too; a background
        // notice (build result, board note) is not.
        if !e["platform_notice"].is_object() && !reviewed {
            let text = e["content"]
                .as_str()
                .map_or_else(|| e["content"].to_string(), str::to_owned);
            self.record_message_request(
                &mut t,
                s,
                &format!(
                    "user:{}",
                    e["id"]
                        .as_str()
                        .ok_or_else(|| anyhow!("Invalid follow-up record"))?
                ),
                &text,
                e["agent_message"].is_object() || webagent_chat::followup::through_outside(&e),
            )
            .await?;
        }
        self.insert_chat(
            &mut t,
            s,
            e["id"]
                .as_str()
                .ok_or_else(|| anyhow!("Invalid follow-up record"))?,
            "user",
            &e["content"],
        )
        .await?;
        // Stored without a run, but the chat's next run reads it.
        if let Some(id) = e["id"].as_str().filter(|_| e["read_later"] == true) {
            let item = json!({"role":"user","content":e["context_content"]});
            self.insert_interaction(&mut t, s, id, "user", &item)
                .await?;
        }
        // A notice in a direct chat (docs/outside-agents.md) waits for the outside agent's next
        // answer.
        if let Some(id) = e["id"].as_str().filter(|_| e["to_outside_agent"] == true) {
            webagent_person_requests::messages::typed_in(&mut t, s, id).await?;
        }
        q["entries"]
            .as_array_mut()
            .ok_or_else(|| anyhow!("Invalid follow-up queue"))?
            .push(e);
        self.queue_write_tx(&mut t, &mut q).await?;
        self.write_document(&mut t, &key, &json!({"digest":digest,"result":result}))
            .await?;
        t.commit().await?;
        self.context_cache
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .invalidate(&self.context_cache_key(s));
        Ok(result.clone())
    }
}

/// The person's answers to requests (`webagent_person_requests`) are not counted as messages,
/// so all the runs they start after one counted message share its steps, however many requests
/// that message's runs left open. `steps_root` on a run names the run the message started;
/// the queue's `steps_runs` names, for each such run, the latest run that went on from it,
/// which holds the running total (a chat has one such run at a time). Requests whose run is
/// unknown share one count per chat.
async fn carry_steps(
    store: &Store,
    t: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    q: &mut Value,
    picked: &[Value],
    next: &mut Value,
) -> Result<()> {
    let mut most: Option<(u64, u64)> = None;
    let mut asked_by: Vec<Option<String>> = Vec::new();
    for entry in picked {
        for run in entry["asked_by_runs"].as_array().into_iter().flatten() {
            asked_by.push(run.as_str().map(str::to_owned));
        }
    }
    for asked in asked_by {
        let asking = match asked {
            Some(id) => stored_run(store, t, &id).await?,
            None => None,
        };
        let root = asking
            .as_ref()
            .and_then(|run| run["steps_root"].as_str().or(run["id"].as_str()))
            .unwrap_or("unknown")
            .to_owned();
        let last = match q["steps_runs"][&root].as_str() {
            Some(id) => stored_run(store, t, id).await?.or(asking),
            None => asking,
        }
        .unwrap_or(Value::Null);
        let steps = last["turns"].as_u64().unwrap_or(0);
        // The time budget goes on too, without the time nothing ran.
        let used = last["clock_started"].as_u64().map_or(
            last["clock_spent"].as_u64().unwrap_or(0),
            |started| {
                last["updated_at"]
                    .as_u64()
                    .unwrap_or(0)
                    .saturating_sub(started)
            },
        );
        if !q["steps_runs"].is_object() {
            q["steps_runs"] = json!({});
        }
        q["steps_runs"][&root] = next["id"].clone();
        if most.is_none_or(|(most, _)| steps >= most) {
            next["steps_root"] = json!(root);
        }
        let (most_steps, most_used) = most.unwrap_or_default();
        most = Some((steps.max(most_steps), used.max(most_used)));
    }
    if let Some((steps, used)) = most {
        next["turns"] = json!(steps);
        next["model_turn"] = json!(0);
        if used > 0 {
            next["clock_started"] = json!(webagent_host_core::now().saturating_sub(used));
        }
    }
    Ok(())
}
async fn stored_run(
    store: &Store,
    t: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    id: &str,
) -> Result<Option<Value>> {
    sqlx::query_scalar::<_, Vec<u8>>("SELECT value FROM docs WHERE key=?")
        .bind(format!("run:{id}"))
        .fetch_optional(&mut **t)
        .await?
        .map(|raw| store.unseal(&raw))
        .transpose()
}
