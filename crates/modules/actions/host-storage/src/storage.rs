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

/// Whether user request `request` is a person's own message, not one an automation, another
/// agent or an outside agent put into the chat.
async fn typed_by_person(
    store: &StorageStore,
    request: &webagent_chat::task_list::Request,
    person: &str,
) -> Result<bool> {
    if request.automated {
        return Ok(false);
    }
    // Requests stored before that mark existed, and another agent's message.
    let id = request
        .message
        .strip_prefix("user:")
        .unwrap_or(&request.message);
    if store
        .get(&format!("run:{id}"))
        .await?
        .is_some_and(|run| intent::started_by_another(&run))
    {
        return Ok(false);
    }
    // A message without a recorded author is the chat owner's.
    let meta = store
        .get(&format!("message_meta:{id}"))
        .await?
        .unwrap_or_default();
    let author = meta["author_id"]
        .as_str()
        .unwrap_or(store.current_user_id());
    Ok(!intent::agent_message(&meta) && author == person)
}

/// Action ledger records on the storage handle; import the trait to call them on `Store`.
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
    fn action_agent_receipt<'a>(
        &'a self,
        agent: &'a str,
        name: &'a str,
        pending: &'a str,
    ) -> impl std::future::Future<Output = Result<Option<Value>>> + Send + 'a;
    fn test_provider_purchase<'a>(
        &'a self,
        key: &'a str,
        result: &'a Value,
    ) -> impl std::future::Future<Output = Result<Value>> + Send + 'a;
    fn test_provider_lookup<'a>(
        &'a self,
        key: &'a str,
    ) -> impl std::future::Future<Output = Result<Option<Value>>> + Send + 'a;
    fn test_provider_effect_count<'a>(
        &'a self,
    ) -> impl std::future::Future<Output = Result<i64>> + Send + 'a;
    /// The human message that authorized run `rid`, or `null` for automated work: a scheduled
    /// prompt or agent message cannot authorize another matching consequential action.
    fn action_origin<'a>(
        &'a self,
        sid: &'a str,
        rid: &'a str,
    ) -> impl std::future::Future<Output = Result<Value>> + Send + 'a;
    /// The user requests run `rid`'s action answers, for its ledger record: `(link, requests)`
    /// as `webagent_actions::links` finds them, each with its message text cut to the policy
    /// limit. The critical tool guard's linked request label (`guarded`), when it names one,
    /// is the link (`guard`). Otherwise a run no user message started (an automation, another
    /// agent) links `automated`. Moves the session's mark so the next record infers only newer
    /// requests.
    fn action_requests<'a>(
        &'a self,
        sid: &'a str,
        origin: &'a Value,
        guarded: Option<&'a str>,
    ) -> impl std::future::Future<Output = Result<(String, Vec<Value>)>> + Send + 'a;
    /// The critical tool guard's view of what the user asked in session `sid`: the newest
    /// `count` requests by label, oldest first. For a run `rid` of an automation whose prompt
    /// the person wrote or accepted (`endorsed`): that prompt as `task`, then only requests
    /// typed since, one more than `count` when some are left out. Messages from other agents
    /// and automations are never included.
    fn guard_messages<'a>(
        &'a self,
        sid: &'a str,
        rid: &'a str,
        count: usize,
    ) -> impl std::future::Future<Output = Result<Vec<(String, String)>>> + Send + 'a;
    /// See [`Ledger::get`].
    fn action_get<'a>(
        &'a self,
        id: &'a str,
    ) -> impl std::future::Future<Output = Result<Option<Value>>> + Send + 'a;
    /// See [`Ledger::find_intent`].
    fn action_match<'a>(
        &'a self,
        resource: &'a str,
        intent: &'a str,
    ) -> impl std::future::Future<Output = Result<Option<Value>>> + Send + 'a;
    /// See [`Ledger::list`].
    fn action_list<'a>(
        &'a self,
        resource: &'a str,
    ) -> impl std::future::Future<Output = Result<Vec<Value>>> + Send + 'a;
    /// See [`Ledger::prepare`].
    fn action_prepare<'a>(
        &'a self,
        candidate: &'a Value,
        separate_from: Option<&'a str>,
    ) -> impl std::future::Future<Output = Result<Value>> + Send + 'a;
    /// See [`Ledger::claim`].
    fn action_claim<'a>(
        &'a self,
        id: &'a str,
        approved: bool,
    ) -> impl std::future::Future<Output = Result<Value>> + Send + 'a;
    /// See [`Ledger::finish`].
    fn action_finish<'a>(
        &'a self,
        id: &'a str,
        claim: &'a str,
        state: &'a str,
        result: &'a Value,
        receipt: &'a Value,
        retry_safe: bool,
    ) -> impl std::future::Future<Output = Result<bool>> + Send + 'a;
    /// See [`Ledger::not_dispatched`].
    fn action_not_dispatched<'a>(
        &'a self,
        id: &'a str,
    ) -> impl std::future::Future<Output = Result<()>> + Send + 'a;
    /// See [`Ledger::recent`].
    fn action_recent<'a>(
        &'a self,
        limit: u32,
    ) -> impl std::future::Future<Output = Result<Vec<Value>>> + Send + 'a;
    /// See [`Ledger::resolve`].
    fn action_resolve<'a>(
        &'a self,
        id: &'a str,
        state: &'a str,
        by: &'a str,
    ) -> impl std::future::Future<Output = Result<Option<Value>>> + Send + 'a;
    /// See [`Ledger::interrupt`].
    fn action_interrupt<'a>(
        &'a self,
        id: &'a str,
    ) -> impl std::future::Future<Output = Result<()>> + Send + 'a;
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
    fn action_agent_receipt<'a>(
        &'a self,
        agent: &'a str,
        name: &'a str,
        pending: &'a str,
    ) -> impl std::future::Future<Output = Result<Option<Value>>> + Send + 'a {
        webagent_boundary::future(async move {
            let scoped = self.for_agent(agent).await?;
            // The receipt is read from the agent plane and unsealed with this handle's codec.
            receipts::read(
                self,
                &scoped.agent_pool,
                &receipts::key(agent, name, pending),
            )
            .await
        })
    }
    fn test_provider_purchase<'a>(
        &'a self,
        key: &'a str,
        result: &'a Value,
    ) -> impl std::future::Future<Output = Result<Value>> + Send + 'a {
        webagent_boundary::future(async move {
            sqlx::query("CREATE TABLE IF NOT EXISTS test_action_provider(idempotency_key TEXT PRIMARY KEY,result BLOB NOT NULL)").execute(&self.app_pool).await?;
            sqlx::query("INSERT OR IGNORE INTO test_action_provider VALUES(?,?)")
                .bind(key)
                .bind(self.seal(result)?)
                .execute(&self.app_pool)
                .await?;
            self.test_provider_lookup(key)
                .await?
                .ok_or_else(|| anyhow::anyhow!("Missing provider receipt"))
        })
    }
    fn test_provider_lookup<'a>(
        &'a self,
        key: &'a str,
    ) -> impl std::future::Future<Output = Result<Option<Value>>> + Send + 'a {
        webagent_boundary::future(async move {
            sqlx::query("CREATE TABLE IF NOT EXISTS test_action_provider(idempotency_key TEXT PRIMARY KEY,result BLOB NOT NULL)").execute(&self.app_pool).await?;
            let raw: Option<Vec<u8>> = sqlx::query_scalar(
                "SELECT result FROM test_action_provider WHERE idempotency_key=?",
            )
            .bind(key)
            .fetch_optional(&self.app_pool)
            .await?;
            raw.map(|v| self.unseal(&v)).transpose()
        })
    }
    fn test_provider_effect_count<'a>(
        &'a self,
    ) -> impl std::future::Future<Output = Result<i64>> + Send + 'a {
        webagent_boundary::future(async move {
            Ok(
                sqlx::query_scalar("SELECT COUNT(*) FROM test_action_provider")
                    .fetch_one(&self.app_pool)
                    .await?,
            )
        })
    }
    fn action_origin<'a>(
        &'a self,
        sid: &'a str,
        rid: &'a str,
    ) -> impl std::future::Future<Output = Result<Value>> + Send + 'a {
        webagent_boundary::future(async move {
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
        })
    }
    fn action_requests<'a>(
        &'a self,
        sid: &'a str,
        origin: &'a Value,
        guarded: Option<&'a str>,
    ) -> impl std::future::Future<Output = Result<(String, Vec<Value>)>> + Send + 'a {
        webagent_boundary::future(async move {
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
        })
    }
    fn guard_messages<'a>(
        &'a self,
        sid: &'a str,
        rid: &'a str,
        count: usize,
    ) -> impl std::future::Future<Output = Result<Vec<(String, String)>>> + Send + 'a {
        webagent_boundary::future(async move {
            let run = self.get(&format!("run:{rid}")).await?.unwrap_or_default();
            let binding = &run["module_binding"];
            // Only what the person typed since they accepted the prompt bears on it: one more
            // than `count` tells the guard that some of it is left out.
            let requester = run["requester_user_id"]
                .as_str()
                .unwrap_or(self.current_user_id());
            let since = (binding["endorsed"] == true)
                .then(|| binding["endorsed_ms"].as_u64().unwrap_or(0) / 1000);
            let count = count + usize::from(since.is_some());
            let requests = self.task_requests(sid).await?;
            let mut messages = Vec::new();
            for request in requests.items.iter().rev() {
                if messages.len() == count || since.is_some_and(|since| request.at < since) {
                    break;
                }
                if typed_by_person(self, request, requester).await? {
                    messages.push((request.id.clone(), request_text(self, sid, request).await?));
                }
            }
            messages.reverse();
            if since.is_some() {
                // A silent automation's prompt is not in the chat; its run keeps it.
                let prompt = match binding["prompt"].as_str() {
                    Some(prompt) => Some(prompt.to_owned()),
                    None => {
                        let stored: Option<Vec<u8>> = sqlx::query_scalar(
                            "SELECT content FROM chat WHERE session_id=? AND run_id=? AND role='user' ORDER BY seq DESC LIMIT 1",
                        )
                        .bind(sid)
                        .bind(rid)
                        .fetch_optional(&self.pool)
                        .await?;
                        stored
                            .map(|raw| self.unseal(&raw))
                            .transpose()?
                            .and_then(|value| value.as_str().map(str::to_owned))
                    }
                };
                // First, so that it never counts as newer than what the person typed: they may
                // have taken it back since it was saved.
                if let Some(prompt) = prompt {
                    messages.insert(0, ("task".to_owned(), prompt));
                }
            }
            Ok(messages)
        })
    }
    fn action_get<'a>(
        &'a self,
        id: &'a str,
    ) -> impl std::future::Future<Output = Result<Option<Value>>> + Send + 'a {
        webagent_boundary::future(async move { action_ledger(self).get(id).await })
    }
    fn action_match<'a>(
        &'a self,
        resource: &'a str,
        intent: &'a str,
    ) -> impl std::future::Future<Output = Result<Option<Value>>> + Send + 'a {
        webagent_boundary::future(
            async move { action_ledger(self).find_intent(resource, intent).await },
        )
    }
    fn action_list<'a>(
        &'a self,
        resource: &'a str,
    ) -> impl std::future::Future<Output = Result<Vec<Value>>> + Send + 'a {
        webagent_boundary::future(async move { action_ledger(self).list(resource).await })
    }
    fn action_prepare<'a>(
        &'a self,
        candidate: &'a Value,
        separate_from: Option<&'a str>,
    ) -> impl std::future::Future<Output = Result<Value>> + Send + 'a {
        webagent_boundary::future(async move {
            action_ledger(self).prepare(candidate, separate_from).await
        })
    }
    fn action_claim<'a>(
        &'a self,
        id: &'a str,
        approved: bool,
    ) -> impl std::future::Future<Output = Result<Value>> + Send + 'a {
        webagent_boundary::future(async move { action_ledger(self).claim(id, approved).await })
    }
    fn action_finish<'a>(
        &'a self,
        id: &'a str,
        claim: &'a str,
        state: &'a str,
        result: &'a Value,
        receipt: &'a Value,
        retry_safe: bool,
    ) -> impl std::future::Future<Output = Result<bool>> + Send + 'a {
        webagent_boundary::future(async move {
            action_ledger(self)
                .finish(id, claim, state, result, receipt, retry_safe)
                .await
        })
    }
    fn action_not_dispatched<'a>(
        &'a self,
        id: &'a str,
    ) -> impl std::future::Future<Output = Result<()>> + Send + 'a {
        webagent_boundary::future(async move { action_ledger(self).not_dispatched(id).await })
    }
    fn action_recent<'a>(
        &'a self,
        limit: u32,
    ) -> impl std::future::Future<Output = Result<Vec<Value>>> + Send + 'a {
        webagent_boundary::future(async move { action_ledger(self).recent(limit).await })
    }
    fn action_resolve<'a>(
        &'a self,
        id: &'a str,
        state: &'a str,
        by: &'a str,
    ) -> impl std::future::Future<Output = Result<Option<Value>>> + Send + 'a {
        webagent_boundary::future(async move { action_ledger(self).resolve(id, state, by).await })
    }
    fn action_interrupt<'a>(
        &'a self,
        id: &'a str,
    ) -> impl std::future::Future<Output = Result<()>> + Send + 'a {
        webagent_boundary::future(async move { action_ledger(self).interrupt(id).await })
    }
}
