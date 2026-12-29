//! Static owner adapters. Implementations retain their existing pools, locks and caches.
//! These methods never own or decide Engine revisions, leases, scheduling or state transitions.
use anyhow::Result;
use serde_json::Value;
use sqlx::{Sqlite, SqliteConnection, Transaction};
use std::future::Future;
pub trait Records: webagent_access::storage::RecordCodec + Sync {
    fn current_user_id(&self) -> &str;
    fn encode_user_record(&self, value: &Value) -> Result<Vec<u8>>;
    fn context_gate(&self) -> &tokio::sync::RwLock<()>;
    fn invalidate(&self, keys: &[String]);
    fn invalidate_context(&self, sid: &str);
    fn reasoning_hashes(&self, source: &[Value]) -> Result<Vec<String>>;
    fn decode_document<'a>(
        &'a self,
        connection: &'a mut SqliteConnection,
        raw: &'a [u8],
    ) -> impl Future<Output = Result<Value>> + Send + 'a;
    fn write_document<'a, 'c>(
        &'a self,
        tx: &'a mut Transaction<'c, Sqlite>,
        key: &'a str,
        value: &'a Value,
    ) -> impl Future<Output = Result<()>> + Send + 'a
    where
        'c: 'a;
    /// The run save's write of `run:{id}`: the save already checked, in `tx` and before any
    /// write, the active session and chat [`Self::write_document`] would check, and
    /// passes the stored run's `_recovery_input` reference it read in `tx` (`prior_input`).
    /// Returns the run counter read in `tx` after the write; after commit the caller keeps the
    /// value it wrote under it ([`Self::keep_saved_document`]), since a fresh read of this write
    /// decodes exactly that value. The default writes through [`Self::write_document`] and
    /// returns `None` (nothing is kept).
    fn write_run_document<'a, 'c>(
        &'a self,
        tx: &'a mut Transaction<'c, Sqlite>,
        key: &'a str,
        value: &'a Value,
        _prior_input: Option<&'a Value>,
        _prior_counter: Option<i64>,
    ) -> impl Future<Output = Result<Option<i64>>> + Send + 'a
    where
        'c: 'a,
    {
        async move {
            self.write_document(tx, key, value).await?;
            Ok(None)
        }
    }
    /// Keep a run the committed save wrote, under the counter its transaction read.
    fn keep_saved_document(&self, _key: &str, _counter: i64, _value: Value) {}
    /// Copy a committed run's bounded health record into the administrator review log.
    /// Evidence only: implementations must never fail or delay authority.
    fn review_log<'a>(&'a self, _run: &'a Value) -> impl Future<Output = ()> + Send + 'a {
        async {}
    }
    /// The requester's saved profile (time zone, display name) for the per-step local time
    /// line, or `None` when unknown. Read once per run; never fails a run.
    fn requester_profile<'a>(
        &'a self,
        _user: &'a str,
    ) -> impl Future<Output = Option<Value>> + Send + 'a {
        async { None }
    }
}
pub trait ChatEffects: Sync {
    fn require_active_session<'a, 'c>(
        &'a self,
        tx: &'a mut Transaction<'c, Sqlite>,
        sid: &'a str,
    ) -> impl Future<Output = Result<()>> + Send + 'a
    where
        'c: 'a;
    fn require_chat<'a, 'c>(
        &'a self,
        tx: &'a mut Transaction<'c, Sqlite>,
        run: &'a Value,
    ) -> impl Future<Output = Result<()>> + Send + 'a
    where
        'c: 'a;
    fn insert_interaction<'a, 'c>(
        &'a self,
        tx: &'a mut Transaction<'c, Sqlite>,
        sid: &'a str,
        run_id: &'a str,
        step: &'a str,
        item: &'a Value,
    ) -> impl Future<Output = Result<()>> + Send + 'a
    where
        'c: 'a;
    fn attach_execution_metadata<'a, 'c>(
        &'a self,
        tx: &'a mut Transaction<'c, Sqlite>,
        sid: &'a str,
        rid: &'a str,
        call_id: &'a str,
        value: &'a Value,
    ) -> impl Future<Output = Result<()>> + Send + 'a
    where
        'c: 'a;
    fn insert_working_message<'a, 'c>(
        &'a self,
        tx: &'a mut Transaction<'c, Sqlite>,
        sid: &'a str,
        rid: &'a str,
        message_id: &'a str,
        text: &'a str,
    ) -> impl Future<Output = Result<()>> + Send + 'a
    where
        'c: 'a;
    /// Show a run's latest unpublished message in place of its open live message.
    fn replace_live_message<'a, 'c>(
        &'a self,
        tx: &'a mut Transaction<'c, Sqlite>,
        sid: &'a str,
        rid: &'a str,
        message_id: &'a str,
        text: &'a str,
    ) -> impl Future<Output = Result<()>> + Send + 'a
    where
        'c: 'a;
    /// Remove a run's open live message before a published message takes its place.
    fn drop_live_message<'a, 'c>(
        &'a self,
        tx: &'a mut Transaction<'c, Sqlite>,
        sid: &'a str,
        rid: &'a str,
    ) -> impl Future<Output = Result<()>> + Send + 'a
    where
        'c: 'a;
    /// Publish a run's open live message in place (a closer or reply panel followed it).
    fn keep_live_message<'a, 'c>(
        &'a self,
        tx: &'a mut Transaction<'c, Sqlite>,
        sid: &'a str,
        rid: &'a str,
    ) -> impl Future<Output = Result<()>> + Send + 'a
    where
        'c: 'a;
    fn insert_chat<'a, 'c>(
        &'a self,
        tx: &'a mut Transaction<'c, Sqlite>,
        sid: &'a str,
        run_id: &'a str,
        role: &'a str,
        content: &'a Value,
    ) -> impl Future<Output = Result<()>> + Send + 'a
    where
        'c: 'a;
    fn queue_session_naming<'a, 'c>(
        &'a self,
        tx: &'a mut Transaction<'c, Sqlite>,
        sid: &'a str,
        run: &'a Value,
    ) -> impl Future<Output = Result<()>> + Send + 'a
    where
        'c: 'a;
    fn followup_publication_guard<'a, 'c>(
        &'a self,
        tx: &'a mut Transaction<'c, Sqlite>,
        sid: &'a str,
    ) -> impl Future<Output = Result<()>> + Send + 'a
    where
        'c: 'a;
}

/// The server's run ceiling when a loop claims a run: `scheduler.max_active_runs` (0: no
/// ceiling). Admission counts the runs going in every loop process against it (`running_runs`
/// in `app.db`) and derives the reserved administrator slots and the per-agent cap from it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Capacity {
    pub ceiling: usize,
}

impl Capacity {
    /// No ceiling (claims outside the loop's run slots, such as follow-up reviews).
    pub const UNBOUNDED: Self = Self { ceiling: 0 };
}

pub trait AdmissionEffects: Sync {
    /// Whether `run` may start now under the server's ceiling (see `Capacity`). With a
    /// ceiling, a yes also takes one of the server's run places for loop process `holder`;
    /// the caller gives it back with [`Self::release_run_place`] when the run stops or its
    /// claim fails.
    fn requester_claim_ready<'a>(
        &'a self,
        run: &'a Value,
        holder: &'a str,
        capacity: Capacity,
    ) -> impl Future<Output = Result<bool>> + Send + 'a;
    /// Give back the server run place `run` holds (none: nothing happens).
    fn release_run_place<'a>(
        &'a self,
        run: &'a str,
    ) -> impl Future<Output = Result<()>> + Send + 'a;
    /// Give back the run places held by loop processes not in `live` (they are gone).
    fn release_places_of_gone_loops<'a>(
        &'a self,
        live: &'a [String],
    ) -> impl Future<Output = Result<()>> + Send + 'a;
    fn reconcile_requester_slots<'a>(&'a self) -> impl Future<Output = Result<()>> + Send + 'a;
    fn reserve_requester_run<'a>(
        &'a self,
        run: &'a Value,
    ) -> impl Future<Output = Result<()>> + Send + 'a;
    /// Admission-lock R6, reserve before reopen: take back `run`'s slot before the run is
    /// saved as going again, without the limits' check (a resumed run is never refused).
    fn retake_requester_slot<'a>(
        &'a self,
        run: &'a Value,
    ) -> impl Future<Output = Result<()>> + Send + 'a;
}
pub trait NotificationEffects: Sync {
    /// Bring the stored requests to the person in line with `run`, in the transaction that
    /// saves it. Only runs of outside agents (`run.outside`) have any.
    fn sync_person_requests<'a, 'c>(
        &'a self,
        _tx: &'a mut Transaction<'c, Sqlite>,
        _run: &'a Value,
    ) -> impl Future<Output = Result<()>> + Send + 'a
    where
        'c: 'a,
    {
        std::future::ready(Ok(()))
    }
    fn stage_run_notification<'a, 'c>(
        &'a self,
        tx: &'a mut Transaction<'c, Sqlite>,
        run: &'a Value,
    ) -> impl Future<Output = Result<()>> + Send + 'a
    where
        'c: 'a;
    fn stage_notification<'a, 'c>(
        &'a self,
        tx: &'a mut Transaction<'c, Sqlite>,
        event_key: &'a str,
        kind: &'a str,
        sid: &'a str,
        rid: Option<&'a str>,
        status: Option<&'a str>,
    ) -> impl Future<Output = Result<()>> + Send + 'a
    where
        'c: 'a;
    /// Bring in-app model health notices and model-problem push jobs in line with the shared
    /// health records. The default does nothing for engines without notices.
    fn sync_model_health_notices(&self, _at: u64) -> impl Future<Output = Result<()>> + Send + '_ {
        std::future::ready(Ok(()))
    }
}
pub trait UsageEffects: Sync {
    fn stage_run_usage_in<'a, 'c>(
        &'a self,
        tx: &'a mut Transaction<'c, Sqlite>,
        run: &'a Value,
    ) -> impl Future<Output = Result<Value>> + Send + 'a
    where
        'c: 'a;
}

pub use webagent_context::ports::AgentMetadata;

pub trait ToolJournal: Sync {
    fn tool_result<'a>(
        &'a self,
        sid: &'a str,
        rid: &'a str,
        call_id: &'a str,
    ) -> impl Future<Output = Result<Option<Value>>> + Send + 'a;
    fn tool_result_origin<'a>(
        &'a self,
        sid: &'a str,
        call_id: &'a str,
    ) -> impl Future<Output = Result<Option<(String, Value)>>> + Send + 'a;
    fn tool_call_record<'a>(
        &'a self,
        sid: &'a str,
        rid: &'a str,
        call_id: &'a str,
    ) -> impl Future<Output = Result<Option<Value>>> + Send + 'a;
}
