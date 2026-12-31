//! Root composition for existing Storage/Chat/Access/Notifications/Usage owners.
//! Engine owns all checkpoint and lease decisions; these adapters keep existing resources.
use super::*;
use crate::history_retention::HistoryRetentionStoreExt;
use crate::session_messaging::SessionMessagingStoreExt;
use webagent_engine::ports::*;
pub type EngineRepository<'a> =
    webagent_engine::repository::Repository<'a, Store, Store, Store, Store, Store>;
#[allow(async_fn_in_trait)]
pub trait EngineRepositoryExt {
    fn engine_repository(&self) -> EngineRepository<'_>;
}
impl EngineRepositoryExt for Store {
    fn engine_repository(&self) -> EngineRepository<'_> {
        EngineRepository::new(
            &self.root,
            &self.pool,
            &self.app_pool,
            &self.agent_id,
            self,
            self,
            self,
            self,
            self,
        )
    }
}
impl Records for Store {
    fn current_user_id(&self) -> &str {
        StoreCore::current_user_id(self)
    }
    fn requester_profile<'a>(
        &'a self,
        user: &'a str,
    ) -> impl std::future::Future<Output = Option<Value>> + Send + 'a {
        async move {
            <StoreCore as webagent_accounts_host::AccountsStore>::user_profile(self, user)
                .await
                .ok()
                .flatten()
        }
    }
    fn encode_user_record(&self, value: &Value) -> Result<Vec<u8>> {
        StoreCore::encode_user_record(self, value)
    }
    fn context_gate(&self) -> &tokio::sync::RwLock<()> {
        &self.context_gate
    }
    // The retired document cache is gone; run writes have nothing else to invalidate.
    fn invalidate(&self, _keys: &[String]) {}
    fn invalidate_context(&self, sid: &str) {
        self.context_cache
            .lock()
            .unwrap()
            .invalidate(&self.context_cache_key(sid));
    }
    fn reasoning_hashes(&self, source: &[Value]) -> Result<Vec<String>> {
        webagent_storage_host::reasoning_cleanup::hashes(source)
    }
    fn decode_document<'a>(
        &'a self,
        connection: &'a mut sqlx::SqliteConnection,
        raw: &'a [u8],
    ) -> impl std::future::Future<Output = Result<Value>> + Send + 'a {
        StoreCore::decode_document(self, connection, raw)
    }
    fn write_document<'a, 'c>(
        &'a self,
        tx: &'a mut sqlx::Transaction<'c, sqlx::Sqlite>,
        key: &'a str,
        value: &'a Value,
    ) -> impl std::future::Future<Output = Result<()>> + Send + 'a
    where
        'c: 'a,
    {
        StoreCore::write_document(self, tx, key, value)
    }
    fn write_run_document<'a, 'c>(
        &'a self,
        tx: &'a mut sqlx::Transaction<'c, sqlx::Sqlite>,
        key: &'a str,
        value: &'a Value,
        prior_input: Option<&'a Value>,
        prior_counter: Option<i64>,
    ) -> impl std::future::Future<Output = Result<Option<i64>>> + Send + 'a
    where
        'c: 'a,
    {
        StoreCore::write_run_document(self, tx, key, value, prior_input, prior_counter)
    }
    fn keep_saved_document(&self, key: &str, counter: i64, value: Value) {
        StoreCore::keep_saved_document(self, key, counter, value)
    }
    fn review_log<'a>(
        &'a self,
        run: &'a Value,
    ) -> impl std::future::Future<Output = ()> + Send + 'a {
        self.log_run_health(run)
    }
}
impl AgentMetadata for Store {
    type Agent = Store;
    fn agent_pool(&self) -> &SqlitePool {
        &self.agent_pool
    }
    fn root(&self) -> &std::path::Path {
        &self.root
    }
    fn for_agent<'a>(
        &'a self,
        agent: &'a str,
    ) -> impl std::future::Future<Output = Result<Self::Agent>> + Send + 'a {
        Store::for_agent(self, agent)
    }
}
impl ChatEffects for Store {
    fn require_active_session<'a, 'c>(
        &'a self,
        tx: &'a mut sqlx::Transaction<'c, sqlx::Sqlite>,
        sid: &'a str,
    ) -> impl std::future::Future<Output = Result<()>> + Send + 'a
    where
        'c: 'a,
    {
        <Store as crate::session::ChatSessionStoreExt>::require_active_session(self, tx, sid)
    }
    fn require_chat<'a, 'c>(
        &'a self,
        tx: &'a mut sqlx::Transaction<'c, sqlx::Sqlite>,
        run: &'a Value,
    ) -> impl std::future::Future<Output = Result<()>> + Send + 'a
    where
        'c: 'a,
    {
        <Store as crate::participation::ParticipationStoreExt>::require_chat(self, tx, run)
    }
    fn insert_interaction<'a, 'c>(
        &'a self,
        tx: &'a mut sqlx::Transaction<'c, sqlx::Sqlite>,
        sid: &'a str,
        run_id: &'a str,
        step: &'a str,
        item: &'a Value,
    ) -> impl std::future::Future<Output = Result<()>> + Send + 'a
    where
        'c: 'a,
    {
        StorageStore::insert_interaction(self, tx, sid, run_id, step, item)
    }
    fn attach_execution_metadata<'a, 'c>(
        &'a self,
        tx: &'a mut sqlx::Transaction<'c, sqlx::Sqlite>,
        sid: &'a str,
        rid: &'a str,
        call_id: &'a str,
        value: &'a Value,
    ) -> impl std::future::Future<Output = Result<()>> + Send + 'a
    where
        'c: 'a,
    {
        StorageStore::attach_execution_metadata(self, tx, sid, rid, call_id, value)
    }
    fn insert_working_message<'a, 'c>(
        &'a self,
        tx: &'a mut sqlx::Transaction<'c, sqlx::Sqlite>,
        sid: &'a str,
        rid: &'a str,
        message_id: &'a str,
        text: &'a str,
    ) -> impl std::future::Future<Output = Result<()>> + Send + 'a
    where
        'c: 'a,
    {
        StorageStore::insert_working_message(self, tx, sid, rid, message_id, text)
    }
    fn replace_live_message<'a, 'c>(
        &'a self,
        tx: &'a mut sqlx::Transaction<'c, sqlx::Sqlite>,
        sid: &'a str,
        rid: &'a str,
        message_id: &'a str,
        text: &'a str,
    ) -> impl std::future::Future<Output = Result<()>> + Send + 'a
    where
        'c: 'a,
    {
        StorageStore::replace_live_message(self, tx, sid, rid, message_id, text)
    }
    fn drop_live_message<'a, 'c>(
        &'a self,
        tx: &'a mut sqlx::Transaction<'c, sqlx::Sqlite>,
        sid: &'a str,
        rid: &'a str,
    ) -> impl std::future::Future<Output = Result<()>> + Send + 'a
    where
        'c: 'a,
    {
        StorageStore::drop_live_message(self, tx, sid, rid)
    }
    fn keep_live_message<'a, 'c>(
        &'a self,
        tx: &'a mut sqlx::Transaction<'c, sqlx::Sqlite>,
        sid: &'a str,
        rid: &'a str,
    ) -> impl std::future::Future<Output = Result<()>> + Send + 'a
    where
        'c: 'a,
    {
        StorageStore::keep_live_message(self, tx, sid, rid)
    }
    fn insert_chat<'a, 'c>(
        &'a self,
        tx: &'a mut sqlx::Transaction<'c, sqlx::Sqlite>,
        sid: &'a str,
        run_id: &'a str,
        role: &'a str,
        content: &'a Value,
    ) -> impl std::future::Future<Output = Result<()>> + Send + 'a
    where
        'c: 'a,
    {
        StorageStore::insert_chat(self, tx, sid, run_id, role, content)
    }
    fn queue_session_naming<'a, 'c>(
        &'a self,
        tx: &'a mut sqlx::Transaction<'c, sqlx::Sqlite>,
        sid: &'a str,
        run: &'a Value,
    ) -> impl std::future::Future<Output = Result<()>> + Send + 'a
    where
        'c: 'a,
    {
        <Store as crate::session::SessionNamingStoreExt>::queue_session_naming(self, tx, sid, run)
    }
    fn followup_publication_guard<'a, 'c>(
        &'a self,
        tx: &'a mut sqlx::Transaction<'c, sqlx::Sqlite>,
        sid: &'a str,
    ) -> impl std::future::Future<Output = Result<()>> + Send + 'a
    where
        'c: 'a,
    {
        <Store as crate::session::FollowupQueueStoreExt>::followup_publication_guard(self, tx, sid)
    }
}

impl AdmissionEffects for Store {
    fn requester_claim_ready<'a>(
        &'a self,
        run: &'a Value,
        holder: &'a str,
        capacity: Capacity,
    ) -> impl std::future::Future<Output = Result<bool>> + Send + 'a {
        StorageStore::requester_claim_ready_within(self, run, holder, capacity)
    }
    fn release_run_place<'a>(
        &'a self,
        run: &'a str,
    ) -> impl std::future::Future<Output = Result<()>> + Send + 'a {
        StorageStore::release_run_place(self, run)
    }
    fn release_places_of_gone_loops<'a>(
        &'a self,
        live: &'a [String],
    ) -> impl std::future::Future<Output = Result<()>> + Send + 'a {
        StorageStore::release_places_of_gone_loops(self, live)
    }
    fn reconcile_requester_slots<'a>(
        &'a self,
    ) -> impl std::future::Future<Output = Result<()>> + Send + 'a {
        StorageStore::reconcile_requester_slots(self)
    }
    fn reserve_requester_run<'a>(
        &'a self,
        run: &'a Value,
    ) -> impl std::future::Future<Output = Result<()>> + Send + 'a {
        StorageStore::reserve_requester_run(self, run)
    }
    fn retake_requester_slot<'a>(
        &'a self,
        run: &'a Value,
    ) -> impl std::future::Future<Output = Result<()>> + Send + 'a {
        StorageStore::retake_requester_slot(self, run)
    }
}
impl NotificationEffects for Store {
    fn sync_person_requests<'a, 'c>(
        &'a self,
        tx: &'a mut sqlx::Transaction<'c, sqlx::Sqlite>,
        run: &'a Value,
    ) -> impl std::future::Future<Output = Result<()>> + Send + 'a
    where
        'c: 'a,
    {
        webagent_person_requests::requests::sync_run_in(tx, self, run)
    }
    fn stage_run_notification<'a, 'c>(
        &'a self,
        tx: &'a mut sqlx::Transaction<'c, sqlx::Sqlite>,
        run: &'a Value,
    ) -> impl std::future::Future<Output = Result<()>> + Send + 'a
    where
        'c: 'a,
    {
        async move {
            StoreCore::stage_run_notification(self, tx, run).await?;
            self.stage_session_notice(tx, run).await
        }
    }
    fn stage_notification<'a, 'c>(
        &'a self,
        tx: &'a mut sqlx::Transaction<'c, sqlx::Sqlite>,
        event_key: &'a str,
        kind: &'a str,
        sid: &'a str,
        rid: Option<&'a str>,
        status: Option<&'a str>,
    ) -> impl std::future::Future<Output = Result<()>> + Send + 'a
    where
        'c: 'a,
    {
        StoreCore::stage_notification(self, tx, event_key, kind, sid, rid, status)
    }
    fn sync_model_health_notices(
        &self,
        at: u64,
    ) -> impl std::future::Future<Output = Result<()>> + Send + '_ {
        Store::sync_model_notices(self, at)
    }
}
impl UsageEffects for Store {
    fn stage_run_usage_in<'a, 'c>(
        &'a self,
        tx: &'a mut sqlx::Transaction<'c, sqlx::Sqlite>,
        run: &'a Value,
    ) -> impl std::future::Future<Output = Result<Value>> + Send + 'a
    where
        'c: 'a,
    {
        webagent_usage::stage_session_total(self, tx, run)
    }
}
impl webagent_usage::SessionRecords for Store {
    async fn previous_run_usage(
        &self,
        tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
        run: &Value,
    ) -> Result<Value> {
        let view_key = format!("run_view:{}", run["id"].as_str().unwrap());
        let previous: Option<Vec<u8>> = sqlx::query_scalar("SELECT value FROM docs WHERE key=?")
            .bind(&view_key)
            .fetch_optional(&mut **tx)
            .await?;
        Ok(previous
            .map(|raw| self.unseal(&raw))
            .transpose()?
            .map_or(Value::Null, |view| view["usage"].clone()))
    }
    async fn read_total(
        &self,
        tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
        sid: &str,
    ) -> Result<Option<Value>> {
        let raw: Option<Vec<u8>> = sqlx::query_scalar("SELECT value FROM docs WHERE key=?")
            .bind(format!("session_usage:{sid}"))
            .fetch_optional(&mut **tx)
            .await?;
        raw.map(|raw| self.unseal(&raw)).transpose()
    }
    async fn write_total(
        &self,
        tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
        sid: &str,
        total: &Value,
    ) -> Result<()> {
        sqlx::query("INSERT INTO docs(key,value) VALUES(?,?) ON CONFLICT(key) DO UPDATE SET value=excluded.value").bind(format!("session_usage:{sid}")).bind(self.encode_user_record(total)?).execute(&mut **tx).await?;
        Ok(())
    }
    // Session totals were only held by the retired document cache.
    fn invalidate_total(&self, _sid: &str) {}
}

impl webagent_engine::runtime::ports::ScopedStorage for Store {
    fn user_pool(&self) -> &SqlitePool {
        &self.pool
    }
    fn application_pool(&self) -> &SqlitePool {
        &self.app_pool
    }
    fn accounts_pool(&self) -> &SqlitePool {
        &self.accounts_pool
    }
    fn models_pool(&self) -> &SqlitePool {
        &self.models_pool
    }
    fn state_root(&self) -> Option<&std::path::Path> {
        Some(self.root.as_path())
    }
    fn owner_models_pool<'a>(
        &'a self,
        owner: &'a str,
    ) -> impl std::future::Future<Output = Option<SqlitePool>> + Send + 'a {
        async move {
            StoreCore::user_models_db(self, owner)
                .await
                .ok()
                .map(|(pool, _)| pool)
        }
    }
    fn agent_id(&self) -> &str {
        &self.agent_id
    }
    fn configure_cache(&self, contexts: usize) {
        StoreCore::configure_cache(self, contexts)
    }
    fn for_user<'a>(
        &'a self,
        user: &'a str,
    ) -> impl std::future::Future<Output = Result<Self>> + Send + 'a {
        Store::for_user(self, user)
    }
    fn all_user_ids(&self) -> impl std::future::Future<Output = Result<Vec<String>>> + Send {
        <StoreCore as webagent_accounts_host::AccountsStore>::all_user_ids(self)
    }
    fn scan_user_ids(&self) -> impl std::future::Future<Output = Result<Vec<String>>> + Send {
        StorageStore::scan_user_ids(self)
    }
    fn session_accounts<'a>(
        &'a self,
        sid: &'a str,
    ) -> impl std::future::Future<Output = Result<Vec<String>>> + Send + 'a {
        async move {
            // The slot table appears with the first run admission; set it up once per process.
            self.requester_slots_schema().await?;
            // Every admitted run holds a slot row naming the account that stores its chat (a
            // shared chat's runs are stored with its owner).
            let users: Vec<String> = sqlx::query_scalar(
                "SELECT DISTINCT owner_id FROM requester_run_slots WHERE session_id=? ORDER BY owner_id",
            )
            .bind(sid)
            .fetch_all(&self.app_pool)
            .await?;
            Ok(users)
        }
    }
    fn contents_mark(&self, user: &str) -> Option<u64> {
        use std::hash::{Hash, Hasher};
        let marks = self.write_marks(user);
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        marks.hash(&mut hasher);
        Some(hasher.finish())
    }
    fn get<'a>(
        &'a self,
        key: &'a str,
    ) -> impl std::future::Future<Output = Result<Option<Value>>> + Send + 'a {
        StoreCore::get(self, key)
    }
    fn run_counter<'a>(
        &'a self,
        id: &'a str,
    ) -> impl std::future::Future<Output = Option<i64>> + Send + 'a {
        async move {
            let key = format!("run:{id}");
            webagent_storage::revisions::document_counter(self.pool_for(&key), &key).await
        }
    }
    fn get_shared<'a>(
        &'a self,
        key: &'a str,
    ) -> impl std::future::Future<Output = Result<Option<std::sync::Arc<Value>>>> + Send + 'a {
        StoreCore::get_shared(self, key)
    }
    fn run_fields<'a>(
        &'a self,
        key: &'a str,
    ) -> impl std::future::Future<Output = Result<Option<std::sync::Arc<Value>>>> + Send + 'a {
        StoreCore::run_fields(self, key)
    }
    fn put<'a>(
        &'a self,
        key: &'a str,
        value: &'a Value,
    ) -> impl std::future::Future<Output = Result<()>> + Send + 'a {
        <Store as StoreExt>::put(self, key, value)
    }
    fn delete<'a>(
        &'a self,
        key: &'a str,
    ) -> impl std::future::Future<Output = Result<()>> + Send + 'a {
        StoreCore::delete(self, key)
    }
    async fn message_readable<'a>(
        &'a self,
        sid: &'a str,
        run_id: &'a str,
        person: &'a str,
    ) -> Result<bool> {
        crate::participation::ParticipationStoreExt::model_message_allowed(
            self, sid, run_id, person,
        )
        .await
    }
    fn attachment_with_data(
        &self,
        record: Value,
    ) -> impl std::future::Future<Output = Result<Value>> + Send + '_ {
        <StorageStore as webagent_files_host_storage::AttachmentStoreExt>::attachment_with_data(
            self, record,
        )
    }
    fn native_fence<'a>(
        &'a self,
        sid: &'a str,
        rid: &'a str,
        pending: &'a str,
        generation: &'a str,
    ) -> impl std::future::Future<Output = Result<()>> + Send + 'a {
        StoreCore::core_native_fence(self, sid, rid, pending, generation)
    }
}
impl webagent_engine::runtime::ports::RunPresentation for Store {
    fn present_run(&self, run: &Value) -> Value {
        webagent_run_presentation::public_run(run)
    }
}

impl webagent_engine::runtime::models::ModelRecords for Store {
    fn application_pool(&self) -> &sqlx::SqlitePool {
        &self.app_pool
    }
    fn accounts_pool(&self) -> &sqlx::SqlitePool {
        &self.accounts_pool
    }
    fn agent_id(&self) -> &str {
        self.current_agent_id()
    }
}

impl ToolJournal for Store {
    fn tool_result<'a>(
        &'a self,
        sid: &'a str,
        rid: &'a str,
        call_id: &'a str,
    ) -> impl std::future::Future<Output = Result<Option<Value>>> + Send + 'a {
        StorageStore::tool_result(self, sid, rid, call_id)
    }
    fn tool_result_origin<'a>(
        &'a self,
        sid: &'a str,
        call_id: &'a str,
    ) -> impl std::future::Future<Output = Result<Option<(String, Value)>>> + Send + 'a {
        StorageStore::tool_result_origin(self, sid, call_id)
    }
    fn tool_call_record<'a>(
        &'a self,
        sid: &'a str,
        rid: &'a str,
        call_id: &'a str,
    ) -> impl std::future::Future<Output = Result<Option<Value>>> + Send + 'a {
        StorageStore::tool_call_record(self, sid, rid, call_id)
    }
}

impl webagent_engine::runtime::ports::SessionRecords for Store {
    fn context<'a>(
        &'a self,
        sid: &'a str,
    ) -> impl std::future::Future<Output = Result<Vec<Value>>> + Send + 'a {
        StorageStore::context(self, sid)
    }
    fn shared_model_context<'a>(
        &'a self,
        sid: &'a str,
        person: &'a str,
    ) -> impl std::future::Future<Output = Result<Vec<Value>>> + Send + 'a {
        <Store as crate::participation::ParticipationStoreExt>::shared_model_context(
            self, sid, person,
        )
    }
    fn drain_message_queues(&self) -> impl std::future::Future<Output = Result<bool>> + Send {
        <Store as crate::participation::ParticipationStoreExt>::drain_message_queues(self)
    }
    fn dispatch_work_pending(&self) -> impl std::future::Future<Output = Result<bool>> + Send {
        <Store as crate::participation::ParticipationStoreExt>::dispatch_work_pending(self)
    }
    fn cleanup_one_reasoning(&self) -> impl std::future::Future<Output = Result<bool>> + Send {
        async move {
            if StorageStore::cleanup_one_reasoning(self).await? {
                return Ok(true);
            }
            // The same background worker trims tool calls the conversation has moved past.
            self.trim_history_when_due().await?;
            Ok(false)
        }
    }
    fn storage_full(&self) -> impl std::future::Future<Output = Result<bool>> + Send {
        <StorageStore as webagent_files_host_storage::StorageLimitsStoreExt>::storage_full(self)
    }
}
