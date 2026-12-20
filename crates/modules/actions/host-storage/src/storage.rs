use anyhow::Result;
use serde_json::Value;
use sqlx::Row;
use webagent_actions::intent;
use webagent_actions::links;
use webagent_actions::receipts;
use webagent_actions::repository::Ledger;
use webagent_chat_host_storage::TaskListStore;
use webagent_host_core::StoreCore;
use webagent_storage_host::StorageStore;

fn action_ledger(store: &StorageStore) -> Ledger<'_, StoreCore> {
    Ledger::new(&store.core, &store.pool, &store.user_id)
}

/// The full text of user request `request` (its first words when the message is gone).
async fn request_text(
    store: &StorageStore,
    sid: &str,
    request: &webagent_chat::task_list::Request,
) -> Result<String> {
    let stored: Option<Vec<u8>> =
        sqlx::query_scalar("SELECT content FROM chat WHERE id=? AND session_id=?")
            .bind(&request.message)
            .bind(sid)
            .fetch_optional(&store.pool)
            .await?;
    let text = match stored {
        Some(raw) => store.unseal(&raw)?.as_str().map(str::to_owned),
        None => None,
    };
    Ok(text.unwrap_or_else(|| request.text.clone()))
}

/// Action ledger records on the storage handle; import the trait to call them on `Store`.
#[allow(async_fn_in_trait)] // Called on the concrete handle, whose futures stay `Send`.
pub trait ActionStore {
    /// Native receipt `id`, read in the caller's agent transaction.
    async fn action_agent_receipt_tx(
        &self,
        tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
        id: &str,
    ) -> Result<Option<Value>>;
    /// Write native receipt `id` in the caller's agent transaction.
    async fn action_agent_receipt_write(
        &self,
        tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
        id: &str,
        hash: &str,
        result: &Value,
    ) -> Result<()>;
    /// Native receipt of an action of `name` for `agent` and pending call `pending`.
    async fn action_agent_receipt(
        &self,
        agent: &str,
        name: &str,
        pending: &str,
    ) -> Result<Option<Value>>;
    async fn test_provider_purchase(&self, key: &str, result: &Value) -> Result<Value>;
    async fn test_provider_lookup(&self, key: &str) -> Result<Option<Value>>;
    async fn test_provider_effect_count(&self) -> Result<i64>;
    /// The human message that authorized run `rid`, or `null` for automated work: a scheduled
    /// prompt or agent message cannot authorize another matching consequential action.
    async fn action_origin(&self, sid: &str, rid: &str) -> Result<Value>;
    /// The user requests run `rid`'s action answers, for its ledger record: `(link, requests)`
    /// as `webagent_actions::links` finds them, each with its message text cut to the policy
    /// limit. The critical tool guard's linked request label (`guarded`), when it names one,
    /// is the link (`guard`). Otherwise a run no user message started (an automation, another
    /// agent) links `automated`. Moves the session's mark so the next record infers only newer
    /// requests.
    async fn action_requests(
        &self,
        sid: &str,
        origin: &Value,
        guarded: Option<&str>,
    ) -> Result<(String, Vec<Value>)>;
    /// The critical tool guard's view of what the user asked in session `sid`: the newest
    /// `count` requests by label, oldest first, then for an automated run `rid` the
    /// instruction it was started with (a scheduled task's prompt), labelled `task`. Messages
    /// from other agents are never included.
    async fn guard_messages(
        &self,
        sid: &str,
        rid: &str,
        count: usize,
    ) -> Result<Vec<(String, String)>>;
    /// See [`Ledger::get`].
    async fn action_get(&self, id: &str) -> Result<Option<Value>>;
    /// See [`Ledger::find_intent`].
    async fn action_match(&self, resource: &str, intent: &str) -> Result<Option<Value>>;
    /// See [`Ledger::list`].
    async fn action_list(&self, resource: &str) -> Result<Vec<Value>>;
    /// See [`Ledger::prepare`].
    async fn action_prepare(&self, candidate: &Value, separate_from: Option<&str>)
        -> Result<Value>;
    /// See [`Ledger::claim`].
    async fn action_claim(&self, id: &str, approved: bool) -> Result<Value>;
    /// See [`Ledger::finish`].
    async fn action_finish(
        &self,
        id: &str,
        claim: &str,
        state: &str,
        result: &Value,
        receipt: &Value,
        retry_safe: bool,
    ) -> Result<bool>;
    /// See [`Ledger::not_dispatched`].
    async fn action_not_dispatched(&self, id: &str) -> Result<()>;
    /// See [`Ledger::recent`].
    async fn action_recent(&self, limit: u32) -> Result<Vec<Value>>;
    /// See [`Ledger::resolve`].
    async fn action_resolve(&self, id: &str, state: &str, by: &str) -> Result<Option<Value>>;
    /// See [`Ledger::interrupt`].
    async fn action_interrupt(&self, id: &str) -> Result<()>;
}

impl ActionStore for StorageStore {
    async fn action_agent_receipt_tx(
        &self,
        tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
        id: &str,
    ) -> Result<Option<Value>> {
        receipts::read_in(self, tx, id).await
    }
    async fn action_agent_receipt_write(
        &self,
        tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
        id: &str,
        hash: &str,
        result: &Value,
    ) -> Result<()> {
        receipts::write_in(self, tx, id, hash, result).await
    }
    async fn action_agent_receipt(
        &self,
        agent: &str,
        name: &str,
        pending: &str,
    ) -> Result<Option<Value>> {
        let scoped = self.for_agent(agent).await?;
        // The receipt is read from the agent plane and unsealed with this handle's codec.
        receipts::read(
            self,
            &scoped.agent_pool,
            &receipts::key(agent, name, pending),
        )
        .await
    }
    async fn test_provider_purchase(&self, key: &str, result: &Value) -> Result<Value> {
        sqlx::query("CREATE TABLE IF NOT EXISTS test_action_provider(idempotency_key TEXT PRIMARY KEY,result BLOB NOT NULL)").execute(&self.app_pool).await?;
        sqlx::query("INSERT OR IGNORE INTO test_action_provider VALUES(?,?)")
            .bind(key)
            .bind(self.seal(result)?)
            .execute(&self.app_pool)
            .await?;
        self.test_provider_lookup(key)
            .await?
            .ok_or_else(|| anyhow::anyhow!("Missing provider receipt"))
    }
    async fn test_provider_lookup(&self, key: &str) -> Result<Option<Value>> {
        sqlx::query("CREATE TABLE IF NOT EXISTS test_action_provider(idempotency_key TEXT PRIMARY KEY,result BLOB NOT NULL)").execute(&self.app_pool).await?;
        let raw: Option<Vec<u8>> =
            sqlx::query_scalar("SELECT result FROM test_action_provider WHERE idempotency_key=?")
                .bind(key)
                .fetch_optional(&self.app_pool)
                .await?;
        raw.map(|v| self.unseal(&v)).transpose()
    }
    async fn test_provider_effect_count(&self) -> Result<i64> {
        Ok(
            sqlx::query_scalar("SELECT COUNT(*) FROM test_action_provider")
                .fetch_one(&self.app_pool)
                .await?,
        )
    }
    async fn action_origin(&self, sid: &str, rid: &str) -> Result<Value> {
        if self
            .get(&format!("run:{rid}"))
            .await?
            .is_some_and(|run| intent::automated_run(&run))
        {
            return Ok(Value::Null);
        }
        if self
            .get(&format!("message_meta:{rid}"))
            .await?
            .is_some_and(|meta| intent::agent_message(&meta))
        {
            return Ok(Value::Null);
        }
        let row = sqlx::query("SELECT id,seq,created_at FROM chat WHERE session_id=? AND run_id=? AND role='user' ORDER BY seq DESC LIMIT 1")
            .bind(sid).bind(rid).fetch_optional(&self.pool).await?;
        Ok(row
            .map(|row| {
                intent::origin(
                    &self.user_id,
                    sid,
                    &row.get::<String, _>("id"),
                    row.get::<i64, _>("seq"),
                    row.get::<i64, _>("created_at"),
                )
            })
            .unwrap_or(Value::Null))
    }
    async fn action_requests(
        &self,
        sid: &str,
        origin: &Value,
        guarded: Option<&str>,
    ) -> Result<(String, Vec<Value>)> {
        let requests = self.task_requests(sid).await?;
        let max = links::LedgerPolicy::live().request_text_max_chars;
        if let Some(request) =
            guarded.and_then(|label| requests.items.iter().find(|request| request.id == label))
        {
            let text = request_text(self, sid, request).await?;
            return Ok((
                "guard".into(),
                vec![links::request_entry(request, &text, max)],
            ));
        }
        if origin.is_null() {
            return Ok(("automated".into(), Vec::new()));
        }
        let list = self
            .task_list_current(sid)
            .await?
            .and_then(|document| serde_json::from_value(document["list"].clone()).ok());
        let mark_key = format!("action_link:{sid}");
        let after = self
            .get(&mark_key)
            .await?
            .and_then(|mark| mark["after"].as_u64())
            .and_then(|n| u32::try_from(n).ok())
            // A session's first record infers only its newest request.
            .unwrap_or_else(|| {
                requests
                    .items
                    .iter()
                    .filter_map(|request| links::label_number(&request.id))
                    .max()
                    .map_or(0, |newest| newest.saturating_sub(1))
            });
        let (kind, found) = links::linked(list.as_ref(), &requests, after);
        let mut entries = Vec::with_capacity(found.len());
        for request in found {
            let text = request_text(self, sid, request).await?;
            entries.push(links::request_entry(request, &text, max));
        }
        if let Some(newest) = requests
            .items
            .iter()
            .filter_map(|request| links::label_number(&request.id))
            .max()
        {
            self.put(&mark_key, &serde_json::json!({"after":newest}))
                .await?;
        }
        Ok((kind.as_str().into(), entries))
    }
    async fn guard_messages(
        &self,
        sid: &str,
        rid: &str,
        count: usize,
    ) -> Result<Vec<(String, String)>> {
        let requests = self.task_requests(sid).await?;
        let skip = requests.items.len().saturating_sub(count);
        let mut messages = Vec::new();
        for request in &requests.items[skip..] {
            messages.push((request.id.clone(), request_text(self, sid, request).await?));
        }
        let automation = self
            .get(&format!("run:{rid}"))
            .await?
            .is_some_and(|run| run["module_binding"].is_object());
        if automation {
            let stored: Option<Vec<u8>> = sqlx::query_scalar(
                "SELECT content FROM chat WHERE session_id=? AND run_id=? AND role='user' ORDER BY seq DESC LIMIT 1",
            )
            .bind(sid)
            .bind(rid)
            .fetch_optional(&self.pool)
            .await?;
            if let Some(text) = stored
                .map(|raw| self.unseal(&raw))
                .transpose()?
                .and_then(|value| value.as_str().map(str::to_owned))
            {
                messages.push(("task".to_owned(), text));
            }
        }
        Ok(messages)
    }
    async fn action_get(&self, id: &str) -> Result<Option<Value>> {
        action_ledger(self).get(id).await
    }
    async fn action_match(&self, resource: &str, intent: &str) -> Result<Option<Value>> {
        action_ledger(self).find_intent(resource, intent).await
    }
    async fn action_list(&self, resource: &str) -> Result<Vec<Value>> {
        action_ledger(self).list(resource).await
    }
    async fn action_prepare(
        &self,
        candidate: &Value,
        separate_from: Option<&str>,
    ) -> Result<Value> {
        action_ledger(self).prepare(candidate, separate_from).await
    }
    async fn action_claim(&self, id: &str, approved: bool) -> Result<Value> {
        action_ledger(self).claim(id, approved).await
    }
    async fn action_finish(
        &self,
        id: &str,
        claim: &str,
        state: &str,
        result: &Value,
        receipt: &Value,
        retry_safe: bool,
    ) -> Result<bool> {
        action_ledger(self)
            .finish(id, claim, state, result, receipt, retry_safe)
            .await
    }
    async fn action_not_dispatched(&self, id: &str) -> Result<()> {
        action_ledger(self).not_dispatched(id).await
    }
    async fn action_recent(&self, limit: u32) -> Result<Vec<Value>> {
        action_ledger(self).recent(limit).await
    }
    async fn action_resolve(&self, id: &str, state: &str, by: &str) -> Result<Option<Value>> {
        action_ledger(self).resolve(id, state, by).await
    }
    async fn action_interrupt(&self, id: &str) -> Result<()> {
        action_ledger(self).interrupt(id).await
    }
}
