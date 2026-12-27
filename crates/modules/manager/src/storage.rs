//! Borrow the existing canonical owner resources; no pools, keys or caches are created here.
use anyhow::Result;
use serde_json::Value;
use sqlx::{Sqlite, SqlitePool, Transaction};
use std::future::Future;
pub trait RecordEffects: Sync {
    fn unseal(&self, bytes: &[u8]) -> Result<Value>;
    fn unseal_agent(&self, _agent: &str, bytes: &[u8]) -> Result<Value> {
        self.unseal(bytes)
    }
    fn encode_user_record(&self, value: &Value) -> Result<Vec<u8>>;
    fn public_usage(&self, value: &Value) -> Value;
    fn record_usage(&self, record: &mut Value, response: &Value);
    fn agent_pool<'a>(
        &'a self,
        id: &'a str,
    ) -> impl Future<Output = Result<SqlitePool>> + Send + 'a;
    fn list_documents<'a>(
        &'a self,
        prefix: &'a str,
    ) -> impl Future<Output = Result<Vec<Value>>> + Send + 'a;
    fn read_document<'a>(
        &'a self,
        key: &'a str,
    ) -> impl Future<Output = Result<Option<Value>>> + Send + 'a;
    fn requester_claim_ready<'a>(
        &'a self,
        run: &'a Value,
    ) -> impl Future<Output = Result<bool>> + Send + 'a;
    fn participation_allows_run<'a>(
        &'a self,
        run: &'a Value,
    ) -> impl Future<Output = Result<bool>> + Send + 'a;
    fn reconcile_requester_slots(&self) -> impl Future<Output = Result<()>> + Send + '_;
    fn require_active_session_in<'a, 'c>(
        &'a self,
        tx: &'a mut Transaction<'c, Sqlite>,
        sid: &'a str,
    ) -> impl Future<Output = Result<()>> + Send + 'a
    where
        'c: 'a;
    fn write_document_in<'a, 'c>(
        &'a self,
        tx: &'a mut Transaction<'c, Sqlite>,
        key: &'a str,
        value: &'a Value,
    ) -> impl Future<Output = Result<()>> + Send + 'a
    where
        'c: 'a;
    /// The newest approved visitor messages of chat `sid` and the agent's closing replies before
    /// message `id` that its `writer` sees, oldest first and shortened for the reviewer.
    fn earlier_messages<'a>(
        &'a self,
        sid: &'a str,
        id: &'a str,
        writer: &'a str,
    ) -> impl Future<Output = Result<Vec<crate::incoming_message::Earlier>>> + Send + 'a;
    /// The pictures `record["pictures"]` names, as data URLs. Fails unless every one is there and
    /// was sent with this message.
    fn review_pictures<'a>(
        &'a self,
        record: &'a Value,
    ) -> impl Future<Output = Result<Vec<String>>> + Send + 'a;
    /// A model answered a review for `agent`: adds its call to the agent's review usage. Never
    /// fails the review: what goes wrong here is logged.
    fn review_used<'a>(
        &'a self,
        agent: &'a str,
        used: &'a crate::ReviewCall<'a>,
    ) -> impl Future<Output = ()> + Send + 'a;
    /// The review of `record` failed: its message does not count toward its sender's limit.
    fn review_uncounted<'a>(
        &'a self,
        record: &'a Value,
    ) -> impl Future<Output = Result<()>> + Send + 'a;
    /// The verdict of `record` is saved: notes the outcome for the agent's owner. Never fails the
    /// review: what goes wrong here is logged.
    fn review_recorded<'a>(&'a self, record: &'a Value) -> impl Future<Output = ()> + Send + 'a;
    /// The message of `record` never reaches the agent: gives back what sending it used up.
    fn review_refused_in<'a, 'c>(
        &'a self,
        tx: &'a mut Transaction<'c, Sqlite>,
        sid: &'a str,
        id: &'a str,
        record: &'a Value,
    ) -> impl Future<Output = Result<()>> + Send + 'a
    where
        'c: 'a;
    /// The message of `record` was accepted: settles what waited for that and returns its run.
    fn review_accepted_in<'a, 'c>(
        &'a self,
        tx: &'a mut Transaction<'c, Sqlite>,
        sid: &'a str,
        id: &'a str,
        record: &'a Value,
    ) -> impl Future<Output = Result<Value>> + Send + 'a
    where
        'c: 'a;
    fn admit_message_in<'a, 'c>(
        &'a self,
        tx: &'a mut Transaction<'c, Sqlite>,
        id: &'a str,
        sid: &'a str,
        run: &'a Value,
        message: &'a Value,
        command_id: &'a str,
    ) -> impl Future<Output = Result<()>> + Send + 'a
    where
        'c: 'a;
}
pub struct Repository<'a, E: RecordEffects> {
    pub(crate) pool: &'a SqlitePool,
    pub(crate) effects: &'a E,
}
impl<'a, E: RecordEffects> Repository<'a, E> {
    pub fn new(pool: &'a SqlitePool, effects: &'a E) -> Self {
        Self { pool, effects }
    }
    pub fn public(&self, record: &Value) -> Value {
        crate::public(record, |usage| self.effects.public_usage(usage))
    }
    pub async fn decorate(&self, messages: &mut [Value]) -> Result<()> {
        for message in messages.iter_mut().filter(|m| m["role"] == "user") {
            if let Some(rid) = message["run_id"].as_str() {
                if let Some(record) = self
                    .effects
                    .read_document(&format!("manager_review:{rid}"))
                    .await?
                {
                    message["admission"] = self.public(&record);
                    // Only for those who manage the agent; the caller takes it out for others.
                    if record["not_reviewed"] == true {
                        message["not_reviewed"] = true.into();
                    }
                }
            }
        }
        Ok(())
    }
}
