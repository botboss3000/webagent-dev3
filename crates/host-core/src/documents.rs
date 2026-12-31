//! Namespaced documents (`docs` rows) on the storage handle: read, list, delete
//! and write, with the Chat lifecycle checks and run-input recovery split that
//! every write applies. Run documents also update the Engine's run index, which
//! lives in the root crate, so `put` refuses them here and the root `Store::put`
//! writes them.
use crate::{now, StoreCore};
use anyhow::{anyhow, bail, Result};
use serde_json::Value;
use webagent_storage::{docs, recovery, revisions, routing};

impl webagent_storage::ScopedCodec for StoreCore {
    fn seal(&self, value: &Value) -> Result<Vec<u8>> {
        StoreCore::seal(self, value)
    }
    fn unseal(&self, data: &[u8]) -> Result<Value> {
        StoreCore::unseal(self, data)
    }
    fn encode_user_record(&self, value: &Value) -> Result<Vec<u8>> {
        StoreCore::encode_user_record(self, value)
    }
}

impl webagent_chat::RecordCodec for StoreCore {
    fn seal(&self, value: &Value) -> Result<Vec<u8>> {
        StoreCore::seal(self, value)
    }
    fn unseal(&self, value: &[u8]) -> Result<Value> {
        StoreCore::unseal(self, value)
    }
    fn encode_user_record(&self, value: &Value) -> Result<Vec<u8>> {
        StoreCore::encode_user_record(self, value)
    }
    fn session_record_in<'a>(
        &'a self,
        connection: &'a mut sqlx::SqliteConnection,
        sid: &'a str,
    ) -> impl std::future::Future<Output = Result<Option<Value>>> + Send + 'a {
        StoreCore::session_record_in(self, connection, sid)
    }
    fn kept_session_row(&self, sid: &str, counter: i64) -> Option<std::sync::Arc<Value>> {
        StoreCore::kept_session_row(self, sid, counter)
    }
    fn keep_session_row(&self, sid: &str, counter: i64, row: &Value) {
        StoreCore::keep_session_row(self, sid, counter, row)
    }
}

// Access borrows the existing cipher, identities and pools; no resource is duplicated.
impl webagent_access::storage::RecordCodec for StoreCore {
    fn seal(&self, value: &Value) -> Result<Vec<u8>> {
        StoreCore::seal(self, value)
    }
    fn unseal(&self, value: &[u8]) -> Result<Value> {
        StoreCore::unseal(self, value)
    }
    fn seal_account(&self, value: &Value) -> Result<Vec<u8>> {
        StoreCore::seal_account(self, value)
    }
    fn unseal_account(&self, value: &[u8]) -> Result<Value> {
        StoreCore::unseal_account(self, value)
    }
    fn encode_application(&self, value: &Value) -> Result<Vec<u8>> {
        self.encode_for_pool(&self.app_pool, value)
    }
    fn seal_agent(&self, value: &Value) -> Result<Vec<u8>> {
        StoreCore::seal_agent(self, value)
    }
    fn unseal_agent(&self, value: &[u8]) -> Result<Value> {
        StoreCore::unseal_agent(self, value)
    }
    fn seal_agent_for(&self, agent: &str, value: &Value) -> Result<Vec<u8>> {
        StoreCore::seal_agent_for(self, agent, value)
    }
    fn unseal_agent_for(&self, agent: &str, value: &[u8]) -> Result<Value> {
        StoreCore::unseal_agent_for(self, agent, value)
    }
    fn session_record_in<'a>(
        &'a self,
        connection: &'a mut sqlx::SqliteConnection,
        sid: &'a str,
    ) -> impl std::future::Future<Output = Result<Option<Value>>> + Send + 'a {
        StoreCore::session_record_in(self, connection, sid)
    }
}

/// LONG-RUN S2: the field a run read without its history carries (`StoreCore::run_fields`).
pub const WITHOUT_HISTORY: &str = "_without_history";

impl StoreCore {
    /// Reconstruct a split recovery record under the reader's transaction.
    pub async fn decode_document(
        &self,
        connection: &mut sqlx::SqliteConnection,
        raw: &[u8],
    ) -> Result<Value> {
        recovery::read_document(connection, self, raw).await
    }

    /// Persist a document and its recovery-input delta in one transaction.
    /// Unchanged items retain their ciphertext; append, replacement, compaction,
    /// and truncation update only affected rows. A metadata reference is published
    /// only alongside its complete item set. No transcript rows are deleted.
    pub async fn write_document(
        &self,
        tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
        key: &str,
        value: &Value,
    ) -> Result<()> {
        if key.starts_with("run:")
            && !matches!(
                value["status"].as_str(),
                Some("completed" | "cancelled" | "failed")
            )
        {
            let sid = value["session_id"]
                .as_str()
                .ok_or_else(|| anyhow!("Run has no session"))?;
            webagent_chat::session::require_active_session(self, tx, sid).await?;
            if !matches!(value["status"].as_str(), Some("stopped" | "recovery")) {
                webagent_chat::shared::require_chat_in(self, tx, value).await?;
            }
        }
        self.store_document(tx, key, value, None, None).await
    }

    /// The run save's write of `run:{id}` (RUN-STEP-RECORDS T3, T5, T6). The caller already
    /// checked, in this same transaction and before any write, that the session is active and
    /// that the chat of the run exists whenever [`Self::write_document`] would check them (the
    /// engine's `save_run_inner` checks a superset), so they are not read again here.
    /// `prior_input` is the stored run's `_recovery_input` reference, read and unsealed by the
    /// caller in this transaction under the run's writer lock (`None`: no stored run, or one
    /// without split input), so the stored metadata is not read and unsealed a second time.
    ///
    /// Returns the run counter read in this transaction right after the write. The caller keeps
    /// the value it wrote (`value`: a fresh read of this write decodes exactly that) under it, and
    /// only after the transaction commits ([`Self::keep_saved_document`]); a failed or uncertain
    /// commit keeps nothing. `None` when the counter could not be read (nothing is kept then).
    /// RUN-SAVE A2: no copy of the run is made here; the caller moves its own.
    ///
    /// `prior_counter`: the run's write counter the caller read in `tx`, under the run's writer
    /// lock and in the same statement as the stored metadata. When it equals the counter of a
    /// copy this process kept (after its own committed save, or after a read that checked every
    /// row against the manifest), no write has touched the run or its rows since, so the stored
    /// rows are the ones `prior_input`'s manifest describes and are not read again (statement
    /// reduction S2, N2). A missing counter, no kept copy (a process start) or a different
    /// counter reads the rows as before.
    pub async fn write_run_document(
        &self,
        tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
        key: &str,
        value: &Value,
        prior_input: Option<&Value>,
        prior_counter: Option<i64>,
    ) -> Result<Option<i64>> {
        if !key.starts_with("run:") {
            bail!("Only run documents are written as run saves");
        }
        let kept = match (prior_input, prior_counter) {
            (Some(_), Some(counter)) => self.kept_document(key, counter),
            _ => None,
        };
        self.store_document(tx, key, value, Some(prior_input), kept.as_deref())
            .await?;
        Ok(revisions::document_counter(&mut **tx, key).await)
    }

    /// Keep a document a committed write stored, tagged with the counter that write's
    /// transaction read after it (see [`Self::write_run_document`]). The next counted read
    /// answers from it with one counter statement while no other write has moved the counter.
    pub fn keep_saved_document(&self, key: &str, counter: i64, value: Value) {
        if revisions::counted(key).is_some() {
            self.keep_document(key, counter, value);
        }
    }

    /// Prepare, split and store `value` under `key` in `tx`. `prior_input`: `Some` when the
    /// caller already read the stored run's `_recovery_input` reference in `tx` (run saves only).
    /// `kept`: this process's copy of the run at the counter the caller read in `tx` under the
    /// run's writer lock, so the stored rows are the ones `prior_input`'s manifest describes and
    /// the copy's input items are those rows' contents (statement reduction S2 N2; RUN-SAVE A3).
    async fn store_document(
        &self,
        tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
        key: &str,
        value: &Value,
        prior_input: Option<Option<&Value>>,
        kept: Option<&Value>,
    ) -> Result<()> {
        webagent_storage::routing::refuse_account_key(key)?;
        // LONG-RUN S2: a run read without its history (`run_fields`) must never replace the
        // stored run: it would drop the history. Every writer of a run document ends here.
        if key.starts_with("run:") && value.get(WITHOUT_HISTORY).is_some() {
            bail!("A run read without its history cannot be saved");
        }
        let prepared;
        let value = if key.starts_with("session:") {
            prepared =
                webagent_chat::session::prepare_session_document(self, tx, key, value, now())
                    .await?;
            &prepared
        } else if key.starts_with("run:")
            && matches!(
                value["status"].as_str(),
                Some("completed" | "cancelled" | "failed")
            )
        {
            // Every writer of a finished run stores it without its input copy.
            prepared = recovery::finished_run(value);
            &prepared
        } else {
            value
        };
        let metadata;
        let stored = if key.starts_with("run:") && value["input"].is_array() {
            metadata = match (prior_input, kept) {
                (Some(Some(prior)), Some(kept)) => {
                    recovery::save_run_input_proven(tx, self, key, value, prior, kept).await?
                }
                (Some(prior), _) => {
                    recovery::save_run_input_after(tx, self, key, value, prior).await?
                }
                (None, _) => recovery::save_run_input(tx, self, key, value).await?,
            };
            &metadata
        } else {
            value
        };
        let encoded = if routing::always_sealed(key) {
            self.seal(stored)?
        } else {
            self.encode_for_pool(self.pool_for(key), stored)?
        };
        docs::upsert(tx, key, &encoded).await
    }

    /// Read and authenticate a namespace-selected document, reconstructing split
    /// recovery input in one snapshot. Only documents with a write counter (session records,
    /// session modes and ability states, run records with their input) are reused, and only
    /// while that counter proves them unchanged (`counted_document`); the loop process shares them.
    pub async fn get(&self, key: &str) -> Result<Option<Value>> {
        self.validate_agent_doc_key(key)?;
        if revisions::counted(key).is_some() {
            return self.counted_document(key).await;
        }
        // RUN-STEP-RECORDS T2: one SELECT is one committed snapshot, so a document stored
        // whole needs no BEGIN/COMMIT around it. Only a document split into input rows is read
        // again, metadata and rows together, in one read transaction.
        let pool = self.pool_for(key);
        let Some(raw) = docs::read(&mut *pool.acquire().await?, key).await? else {
            return Ok(None);
        };
        let value = self.unseal(&raw)?;
        if value.get("_recovery_input").is_none() {
            return Ok(Some(value));
        }
        let mut tx = pool.begin().await?;
        let result = match docs::read(&mut tx, key).await? {
            Some(raw) => Some(self.decode_document(&mut tx, &raw).await?),
            None => None,
        };
        tx.commit().await?;
        Ok(result)
    }

    /// [`Self::get`] for a reader that only looks (RUN-SAVE A6). A counted document kept at the
    /// counter read now (one statement, one committed snapshot, exactly as `counted_document`
    /// checks it) is shared with the kept copy instead of copied. Anything else is read by
    /// [`Self::get`], unchanged: the answer is always the whole document.
    pub async fn get_shared(&self, key: &str) -> Result<Option<std::sync::Arc<Value>>> {
        self.validate_agent_doc_key(key)?;
        if let Some(value) = self.kept_now(key).await {
            return Ok(Some(value));
        }
        Ok(self.get(key).await?.map(std::sync::Arc::new))
    }

    /// LONG-RUN S2: **the run's fields without its history**, for a reader that only looks and
    /// reads no `input`. A run kept at the counter read now is shared whole, as
    /// [`Self::get_shared`] shares it. Otherwise one statement (one committed snapshot) and one
    /// decrypt of its small-fields row, no history row: the answer has every field but `input`,
    /// carries [`WITHOUT_HISTORY`] `= true`, and can never be saved (every run write refuses
    /// it, `store_document`). A run stored whole (a finished run) is returned whole.
    pub async fn run_fields(&self, key: &str) -> Result<Option<std::sync::Arc<Value>>> {
        if !key.starts_with("run:") {
            bail!("run_fields reads run documents only");
        }
        self.validate_agent_doc_key(key)?;
        if let Some(value) = self.kept_now(key).await {
            return Ok(Some(value));
        }
        let Some(raw) = docs::read(&mut *self.pool_for(key).acquire().await?, key).await? else {
            return Ok(None);
        };
        let mut value = self.unseal(&raw)?;
        if let Some(fields) = value.as_object_mut() {
            if fields.remove("_recovery_input").is_some() {
                fields.remove("input");
                fields.insert(WITHOUT_HISTORY.to_owned(), Value::Bool(true));
                webagent_storage::cache::note_without_history();
            }
        }
        Ok(Some(std::sync::Arc::new(value)))
    }

    /// The copy of counted document `key` this process keeps at the counter read now (one
    /// statement), shared; counted as a shared read (LONG-RUN S1).
    async fn kept_now(&self, key: &str) -> Option<std::sync::Arc<Value>> {
        revisions::counted(key)?;
        let counter = revisions::document_counter(self.pool_for(key), key).await?;
        let value = self.kept_document(key, counter)?;
        webagent_storage::cache::note_shared();
        Some(value)
    }

    /// The session record `session:{sid}` (see [`Self::get`]).
    pub async fn session_record(&self, sid: &str) -> Result<Option<Value>> {
        self.counted_document(&format!("session:{sid}")).await
    }

    /// A counted document (`revisions::counted`). One indexed read of its write counter (one
    /// statement, so one committed snapshot) answers from this process's copy when the copy
    /// was read at that counter; otherwise the counter and the document are read in one read
    /// transaction, decoded, and kept under that counter. Every write of the document moves
    /// the counter inside the writing transaction (`webagent_storage::revisions` triggers), so
    /// an equal counter is the same committed document; a missing or unreadable counter reads
    /// the document again and keeps nothing.
    async fn counted_document(&self, key: &str) -> Result<Option<Value>> {
        let pool = self.pool_for(key);
        if let Some(counter) = revisions::document_counter(pool, key).await {
            if let Some(value) = self.kept_document(key, counter) {
                return Ok(Some((*value).clone()));
            }
        }
        // Statement reduction S2 item 5: a document that is never split into input rows (every
        // counted family but `run:`) is read with its counter in one statement, which is one
        // committed snapshot, instead of BEGIN, counter, SELECT, COMMIT. A run, or a failed
        // statement, takes the read transaction below as before.
        if !key.starts_with("run:") {
            if let Ok((counter, raw)) =
                revisions::document_with_counter(&mut *pool.acquire().await?, key).await
            {
                let result = match raw {
                    Some(raw) => Some(self.unseal(&raw)?),
                    None => None,
                };
                if result
                    .as_ref()
                    .is_none_or(|value| value.get("_recovery_input").is_none())
                {
                    if let (Some(counter), Some(value)) = (counter, &result) {
                        self.keep_document(key, counter, value.clone());
                    }
                    return Ok(result);
                }
            }
        }
        let mut tx = pool.begin().await?;
        let counter = revisions::document_counter(&mut *tx, key).await;
        let result = match docs::read(&mut tx, key).await? {
            Some(raw) => Some(self.decode_document(&mut tx, &raw).await?),
            None => None,
        };
        tx.commit().await?;
        if let (Some(counter), Some(value)) = (counter, &result) {
            self.keep_document(key, counter, value.clone());
        }
        Ok(result)
    }

    /// The session record read inside the caller's transaction `tx`, so it answers for that
    /// transaction's snapshot exactly as `SELECT value FROM docs` there would (including the
    /// transaction's own uncommitted writes, which move the counter away from any kept copy).
    /// Uses a kept copy only when the counter read in `tx` equals its tag; never keeps what it
    /// reads, since `tx` may still roll back.
    pub async fn session_record_in(
        &self,
        connection: &mut sqlx::SqliteConnection,
        sid: &str,
    ) -> Result<Option<Value>> {
        let key = format!("session:{sid}");
        if let Some(counter) = revisions::document_counter(&mut *connection, &key).await {
            if let Some(value) = self.kept_document(&key, counter) {
                return Ok(Some((*value).clone()));
            }
        }
        match docs::read(connection, &key).await? {
            Some(raw) => Ok(Some(self.unseal(&raw)?)),
            None => Ok(None),
        }
    }

    fn kept_document(&self, key: &str, counter: i64) -> Option<std::sync::Arc<Value>> {
        self.context_cache
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .counted_records
            .get(&self.context_cache_key(key), counter)
    }

    /// Keep a document read in one committed snapshot together with `counter`.
    fn keep_document(&self, key: &str, counter: i64, value: Value) {
        self.context_cache
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .counted_records
            .insert(
                &self.context_cache_key(key),
                counter,
                std::sync::Arc::new(value),
            );
    }

    /// The session's list row kept at exactly the record write counter the reader's own
    /// transaction saw (`webagent_chat::RecordCodec::kept_session_row`).
    pub fn kept_session_row(&self, sid: &str, counter: i64) -> Option<std::sync::Arc<Value>> {
        self.context_cache
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .session_rows
            .get(&self.context_cache_key(sid), counter)
    }

    /// Keep a list row made from a record read in one committed snapshot with `counter`.
    pub fn keep_session_row(&self, sid: &str, counter: i64, row: &Value) {
        self.context_cache
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .session_rows
            .insert(
                &self.context_cache_key(sid),
                counter,
                std::sync::Arc::new(row.clone()),
            );
    }

    /// Write a non-run document through its lifecycle guards, then invalidate the
    /// affected disposable caches. Run documents go through the root `Store::put`.
    pub async fn put(&self, key: &str, value: &Value) -> Result<()> {
        if key.starts_with("run:") {
            bail!("Run documents are written through the run index");
        }
        self.validate_agent_doc_key(key)?;
        let session_id = key.strip_prefix("session:");
        let _context_guard = match session_id {
            Some(_) => Some(self.context_gate.write().await),
            None => None,
        };
        let mut tx = self.pool_for(key).begin().await?;
        self.write_document(&mut tx, key, value).await?;
        tx.commit().await?;
        self.invalidate_document(key);
        Ok(())
    }

    /// Read, change and write one non-run, non-session document as a single step: the write lock
    /// is taken before the read (`BEGIN IMMEDIATE`), so two processes changing the same list wait
    /// for each other instead of one undoing the other's change. `change` gets the stored value
    /// (None when absent) and returns the value to store (None deletes it) and its own result.
    pub async fn update<R>(
        &self,
        key: &str,
        change: impl FnOnce(Option<Value>) -> (Option<Value>, R),
    ) -> Result<R> {
        if key.starts_with("run:") || key.starts_with("session:") {
            bail!("Run and session documents have their own writers");
        }
        self.validate_agent_doc_key(key)?;
        let mut tx = self.pool_for(key).begin_with("BEGIN IMMEDIATE").await?;
        let current = match docs::read(&mut tx, key).await? {
            Some(raw) => Some(self.decode_document(&mut tx, &raw).await?),
            None => None,
        };
        let (next, result) = change(current);
        match next {
            Some(value) => self.write_document(&mut tx, key, &value).await?,
            None => docs::remove(&mut tx, key).await?,
        }
        tx.commit().await?;
        self.invalidate_document(key);
        Ok(result)
    }

    /// Delete a namespace document and any owned recovery rows together before
    /// invalidating caches.
    pub async fn delete(&self, key: &str) -> Result<()> {
        self.validate_agent_doc_key(key)?;
        let _context_guard = match key.strip_prefix("session:") {
            Some(_) => Some(self.context_gate.write().await),
            None => None,
        };
        let mut tx = self.pool_for(key).begin().await?;
        docs::remove(&mut tx, key).await?;
        tx.commit().await?;
        self.invalidate_document(key);
        Ok(())
    }

    /// Read matching authority documents in one snapshot and reconstruct any split
    /// run inputs.
    pub async fn list(&self, prefix: &str) -> Result<Vec<Value>> {
        self.validate_agent_doc_key(prefix)?;
        webagent_storage::routing::refuse_account_prefix(prefix)?;
        let mut tx = self.pool_for(prefix).begin().await?;
        let rows = docs::scan(&mut tx, prefix).await?;
        let mut values = Vec::with_capacity(rows.len());
        for raw in rows {
            values.push(self.decode_document(&mut tx, &raw).await?);
        }
        tx.commit().await?;
        Ok(values)
    }

    /// How many documents [`Self::list`] would return for `prefix`, without decoding them.
    pub async fn count(&self, prefix: &str) -> Result<usize> {
        self.validate_agent_doc_key(prefix)?;
        webagent_storage::routing::refuse_account_prefix(prefix)?;
        Ok(usize::try_from(
            docs::count(self.pool_for(prefix), prefix).await?,
        )?)
    }

    /// The last `limit` model interactions of session `sid`, oldest first, as
    /// `(seq, run_id, item)`. Callers check session authority first.
    pub async fn session_interactions(
        &self,
        sid: &str,
        limit: i64,
    ) -> Result<Vec<(i64, String, Value)>> {
        let rows: Vec<(i64, String, Vec<u8>)> = sqlx::query_as(
            "SELECT seq,run_id,item FROM interactions WHERE session_id=? ORDER BY seq DESC LIMIT ?",
        )
        .bind(sid)
        .bind(limit)
        .fetch_all(&self.pool)
        .await?;
        rows.into_iter()
            .rev()
            .map(|(seq, run, item)| Ok((seq, run, self.unseal(&item)?)))
            .collect()
    }

    /// Sequence numbers of session `sid`'s interactions that hold messages from the queue: those
    /// that joined a running run, or together started the next one.
    pub async fn queued_message_steps(&self, sid: &str) -> Result<Vec<i64>> {
        Ok(sqlx::query_scalar(
            "SELECT seq FROM interactions WHERE session_id=? AND step GLOB 'followup:*'",
        )
        .bind(sid)
        .fetch_all(&self.pool)
        .await?)
    }

    /// Drop the document's cache entry and, for a session, its assembled context.
    pub fn invalidate_document(&self, key: &str) {
        if let Some(sid) = key.strip_prefix("session:") {
            self.context_cache
                .lock()
                .unwrap_or_else(|error| error.into_inner())
                .invalidate(&self.context_cache_key(sid));
        }
    }
}
