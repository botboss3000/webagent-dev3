//! Session metadata stays in the user-owned AEAD document, not plaintext columns.
//! V2 reference: sessions.title/pinned/status/created_at and durable read markers.
//! V3 uses a sequence cursor instead of a wall-clock read marker. Activity is
//! distinct from metadata edits; public chat publication owns timestamp updates.
// Traits of sibling storage modules that are private in storage/mod.rs, reachable from here.
pub use super::followup_queue::FollowupQueueStoreExt;
pub use super::main_notes::MainNotesStoreExt;
pub use super::naming::SessionNamingStoreExt;
pub use super::session_messaging::SessionMessagingStoreExt;
use super::*;
use std::collections::HashSet;
use webagent_access_host_storage::AccessPolicyStore;
use webagent_chat_host_storage::SharedChatStore;
use webagent_files_host_storage::AttachmentStoreExt;

pub use webagent_chat::session::with_session_metadata;
#[cfg(any(test, feature = "test-support"))]
pub use webagent_chat::session::MIGRATION_KEY;
pub use webagent_chat::session::{
    ArchivedSession, SessionLifecycle, SessionMetadata, SessionPatch, SessionPatchOutcome,
    SessionStatus,
};

/// Which sessions a permanent deletion accepts.

/// Per-session documents keyed `{prefix}:{sid}` that go with their session.
const SESSION_OWNED_PREFIXES: [&str; 18] = [
    "session_mode",
    "auto_plus",
    "session_checkpoint",
    // The chat's tool-result list (`webagent_context::projection`).
    "session_projection",
    "core_spawn_origin",
    "session_ability_state",
    "session_usage",
    "manager_pending",
    "session_naming",
    "administrator_host",
    "administrator_browser",
    "administrator_notice",
    "action_link",
    "session_improvements",
    "improvement_pending",
    "issue_consent",
    // The chat's own copy of the Main Notes, never the notes themselves (#641).
    "session_main_notes",
    // A hidden Chat designer session's latest proposal (`module_state:designer:{sid}`).
    "module_state:designer",
];

/// Receipt namespaces keyed `{prefix}:{sid}:...` that go with their session.
const SESSION_OWNED_RECEIPTS: [&str; 12] = [
    "receipt:message",
    "receipt:queue",
    "receipt:agent_message",
    "receipt:messaging_route",
    "receipt:session:patch",
    "receipt:session:lifecycle",
    "receipt:session:history",
    "receipt:base",
    "receipt:voice",
    "receipt:chat_controls",
    "receipt:session_mode",
    "administrator_receipt",
];

/// Key prefix of the action ledger, whose records are no session's.
const ACTION_LEDGER: &str = "action:";

/// The ids that decide which session a document belongs to (as plain text, `doc_owner`):
/// its `session_id`, `session.id`, `result.session.id` and `result.session_id`; its
/// `result.id` and `result.run_id`; and a messaging route's two session ids. Ids only.
#[derive(Default, serde::Serialize, serde::Deserialize)]
struct DocOwners {
    #[serde(default, rename = "s")]
    sessions: Vec<String>,
    #[serde(default, rename = "r")]
    result_id: Option<String>,
    #[serde(default, rename = "rr")]
    result_run_id: Option<String>,
    #[serde(default, rename = "m")]
    route_sessions: Vec<String>,
}

impl DocOwners {
    fn of(record: &Value) -> Self {
        let text = |value: &Value| value.as_str().map(str::to_owned);
        Self {
            sessions: [
                &record["session_id"],
                &record["session"]["id"],
                &record["result"]["session"]["id"],
                &record["result"]["session_id"],
            ]
            .into_iter()
            .filter_map(text)
            .collect(),
            result_id: text(&record["result"]["id"]),
            result_run_id: text(&record["result"]["run_id"]),
            route_sessions: [
                &record["scope"]["source_session_id"],
                &record["scope"]["target_session_id"],
            ]
            .into_iter()
            .filter_map(text)
            .collect(),
        }
    }
}

/// Whether `session` qualifies as a reusable blank draft of `agent_id`.
fn draft_candidate(session: &Value, agent_id: &str) -> bool {
    session["status"] == "active"
        && session["agent_id"].as_str().unwrap_or("shared_default") == agent_id
        && session["main_chat"] != true
        && !webagent_storage::revisions::unlisted(session)
        && !session["parent_session_id"].is_string()
        && session["auto_naming"]["stage"] == "awaiting_message"
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Erase {
    /// The user deletes one archived, non-Main Chat session.
    Archived,
    /// The owner deletes the session's agent.
    AgentDeletion,
}

/// Chat repositories receive the Store codec; user-plane writes keep the owner's
/// administrator-plaintext policy while `seal` always encrypts.
impl webagent_chat::RecordCodec for crate::Store {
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

/// How long a hidden Chat designer session is kept after creation (docs/designer-agent.md).
pub const HIDDEN_SESSION_SECONDS: i64 = 86_400;

/// How many recent unused hidden sessions `erase_unused_hidden_sessions` spares at most besides the one just made,
/// so one more than this can exist.
pub const SPARED_UNUSED: usize = 5;

/// The hidden session field that orders sessions made in the same second: milliseconds, strictly increasing for
/// each one made (see the Designer's `next_order`). A record without it counts as made at the start of its second.
pub const DESIGNER_ORDER: &str = "designer_order";

/// How many counting sessions each agent has.
pub(crate) type SessionsPerAgent = std::collections::BTreeMap<String, usize>;

/// Adds the sessions of the plain facts that count: not the deleted and the hidden Designer ones.
pub(crate) fn count_facts(
    agents: &mut SessionsPerAgent,
    facts: &[webagent_storage::revisions::SessionFacts],
) {
    for session in facts {
        if session.status.as_deref() != Some("deleted")
            && !session.has(webagent_storage::revisions::FLAG_HIDDEN)
        {
            let agent = session.agent_id.as_deref().unwrap_or("shared_default");
            *agents.entry(agent.to_owned()).or_default() += 1;
        }
    }
}

/// [`count_facts`] for one decrypted record.
pub(crate) fn count_record(agents: &mut SessionsPerAgent, session: &Value) {
    if session["status"] != "deleted" && session["designer_hidden"] != true {
        let agent = session["agent_id"].as_str().unwrap_or("shared_default");
        *agents.entry(agent.to_owned()).or_default() += 1;
    }
}

/// The sessions of agents the person can still open. The session list leaves out those of an agent
/// that was removed or no longer admits them, so they could not delete one to make room (#918).
/// Such sessions are kept, and count again once the agent is back. An access check that fails for
/// another reason keeps them counted.
pub(crate) async fn within_reach(store: &Store, agents: SessionsPerAgent) -> Result<usize> {
    let mut count = 0;
    for (agent, sessions) in agents {
        let open = match store.live_access(store.current_user_id(), &agent).await {
            Ok(access) => access.admitted(),
            Err(_) => {
                sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM agent_directory WHERE id=?)")
                    .bind(&agent)
                    .fetch_one(&store.app_pool)
                    .await?
            }
        };
        if open {
            count += sessions;
        }
    }
    Ok(count)
}

/// Store methods of this file as a root-local extension trait (root split S1): the root's
/// `Store` can become a plain alias of the storage handle once no inherent impl remains.
#[allow(async_fn_in_trait)]
pub trait ChatSessionStoreExt {
    async fn touch_session_activity(
        &self,
        tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
        sid: &str,
    ) -> Result<()>;
    async fn post_audit_pass(&self, sid: &str, notice_id: &str, text: &str) -> Result<bool>;
    fn summary_in(&self, session: &Value) -> Result<Value>;
    async fn ordered_sessions(&self) -> Result<Vec<Value>>;
    async fn ordered_sessions_status(&self, archived: bool) -> Result<Vec<Value>>;
    async fn ordered_visible_sessions_status(&self, archived: bool) -> Result<Vec<Value>>;
    async fn session_has_content(&self, sid: &str) -> Result<bool>;
    async fn first_user_message(&self, sid: &str, earliest: i64) -> Result<Option<(Value, i64)>>;
    async fn session_facts(&self) -> Option<Vec<webagent_storage::revisions::SessionFacts>>;
    async fn live_session_count(&self) -> Result<usize>;
    async fn reusable_draft_session(&self, agent_id: &str) -> Result<Option<Value>>;
    async fn reusable_draft_session_decrypting(&self, agent_id: &str) -> Result<Option<Value>>;
    async fn spawn_child_sessions(&self, sid: &str) -> Result<Vec<Value>>;
    /// Permanently erase this account's hidden Chat designer sessions created at least 24 hours
    /// before `now`; returns when the next one is due, or `None` when none is left.
    async fn expire_hidden_sessions(&self, now: i64) -> Result<Option<i64>>;
    /// Permanently erase this account's hidden Chat designer sessions that have no message yet, except `keep` (the
    /// one just made) and up to [`SPARED_UNUSED`] of the newest others made after `spare_after` (a first message
    /// may still be being admitted to each). Newest goes by [`DESIGNER_ORDER`], then id, so the choice is certain.
    async fn erase_unused_hidden_sessions(&self, spare_after: i64, keep: &str) -> Result<usize>;
    async fn purge_deleted_session(&self, sid: &str) -> Result<bool>;
    async fn session_statistics_page(
        &self,
        archived: bool,
        offset: usize,
        limit: usize,
    ) -> Result<(Vec<Value>, Option<usize>)>;
    async fn patch_session(&self, sid: &str, patch: &SessionPatch) -> Result<SessionPatchOutcome>;
    #[cfg(any(test, feature = "test-support"))]
    async fn session_available(&self, sid: &str) -> Result<bool>;
    async fn cancel_session_work(
        &self,
        tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
        sid: &str,
    ) -> Result<()>;
    async fn lifecycle_session(
        &self,
        sid: &str,
        body: &SessionLifecycle,
        unarchive: bool,
    ) -> Result<SessionPatchOutcome>;
    async fn delete_session(
        &self,
        sid: &str,
        body: &SessionLifecycle,
    ) -> Result<SessionPatchOutcome>;
    async fn record_missing_owners(&self) -> Result<()>;
    async fn erase_sessions_idle_before(&self, before: i64) -> Result<u64>;
    async fn delete_agent_session(&self, sid: &str) -> Result<()>;
    async fn erase_session(
        &self,
        sid: &str,
        body: &SessionLifecycle,
        mode: Erase,
    ) -> Result<SessionPatchOutcome>;
    /// Read one session's public metadata.
    async fn session_read_summary(&self, sid: &str) -> Result<Value>;
    /// Check under the caller's write transaction, never a cached snapshot.
    async fn require_active_session(
        &self,
        tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
        sid: &str,
    ) -> Result<()>;
}
impl ChatSessionStoreExt for Store {
    /// Called only after a newly inserted public chat row, in its transaction.
    async fn touch_session_activity(
        &self,
        tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
        sid: &str,
    ) -> Result<()> {
        webagent_chat::session::touch_session_activity(self, tx, sid).await
    }

    /// Post a build auditor's pass into a session as a user-facing notice the model never
    /// reads (no run starts), and mark the session complete unless its flag asks for
    /// something else (input, waiting, failure, error or stop). Returns false when the notice
    /// was already posted or the session is gone.
    async fn post_audit_pass(&self, sid: &str, notice_id: &str, text: &str) -> Result<bool> {
        let session_key = format!("session:{sid}");
        let _guard = self.context_gate.write().await;
        let mut tx = self.pool.begin().await?;
        sqlx::query("UPDATE docs SET key=key WHERE key=?")
            .bind(&session_key)
            .execute(&mut *tx)
            .await?;
        let Some(raw) = sqlx::query_scalar::<_, Vec<u8>>("SELECT value FROM docs WHERE key=?")
            .bind(&session_key)
            .fetch_optional(&mut *tx)
            .await?
        else {
            tx.rollback().await?;
            return Ok(false);
        };
        let inserted = sqlx::query("INSERT INTO chat(id,session_id,run_id,role,content,created_at) VALUES(?,?,'','notice',?,strftime('%s','now')) ON CONFLICT(id) DO NOTHING")
            .bind(notice_id)
            .bind(sid)
            .bind(self.encode_user_record(&json!({"kind":"audit","text":text}))?)
            .execute(&mut *tx)
            .await?
            .rows_affected();
        if inserted == 0 {
            tx.rollback().await?;
            return Ok(false);
        }
        self.touch_session_activity(&mut tx, sid).await?;
        let mut session = self.unseal(&raw)?;
        let settled = matches!(
            session["flag"].as_str(),
            None | Some("complete" | "unverified" | "incomplete" | "unflagged")
        );
        if settled && session["status"] == "active" {
            let revision = session["metadata_revision"]
                .as_u64()
                .unwrap_or(0)
                .saturating_add(1);
            session["last_active_at"] = json!(webagent_host_core::now());
            session["flag"] = json!("complete");
            session["flag_source"] = json!("system");
            session["notification"] = json!("Build audit passed");
            session["notification_pending"] = json!(false);
            session["flag_set_at"] = json!(webagent_host_core::now());
            session["flag_dismissed"] = json!(false);
            session["metadata_revision"] = json!(revision);
            self.write_document(&mut tx, &session_key, &session).await?;
            let result = json!({"session":self.summary_in(&session)?});
            sqlx::query(
                "INSERT INTO events(session_id,kind,payload) VALUES(?, 'session_updated', ?)",
            )
            .bind(sid)
            .bind(self.encode_user_record(&result)?)
            .execute(&mut *tx)
            .await?;
        }
        tx.commit().await?;
        self.context_cache
            .lock()
            .unwrap()
            .invalidate(&self.context_cache_key(sid));
        Ok(true)
    }

    /// The public summary of one session document.
    fn summary_in(&self, session: &Value) -> Result<Value> {
        let mut summary = webagent_chat::session::public_session(session)?;
        public_run_note(&mut summary);
        Ok(summary)
    }

    /// List active public sessions using the canonical pin/activity ordering.
    async fn ordered_sessions(&self) -> Result<Vec<Value>> {
        self.ordered_sessions_status(false).await
    }

    /// Project active or archived public sessions and order pins, activity and identities deterministically.
    async fn ordered_sessions_status(&self, archived: bool) -> Result<Vec<Value>> {
        let mut summaries =
            webagent_chat::session::ordered_sessions_status(&self.pool, self, archived).await?;
        summaries.iter_mut().for_each(public_run_note);
        Ok(summaries)
    }

    /// Project the sessions a person should see: Main Chat, every archived session and
    /// each active conversation with a public message or started by an outside agent, which
    /// may only call tools. An untouched new conversation is a draft, not an active list row.
    async fn ordered_visible_sessions_status(&self, archived: bool) -> Result<Vec<Value>> {
        use webagent_storage::revisions as rev;
        let wanted = if archived { "archived" } else { "active" };
        // The plain session facts name the records that can match, so the others are not
        // decrypted; without facts every record is read as before.
        let ids: Option<Vec<String>> = self.session_facts().await.map(|facts| {
            facts
                .into_iter()
                .filter(|s| s.status.as_deref() == Some(wanted) && !s.has(rev::UNLISTED))
                .map(|s| s.id)
                .collect()
        });
        let mut summaries = webagent_chat::session::ordered_sessions_among(
            &self.pool,
            self,
            archived,
            ids.as_deref(),
        )
        .await?;
        summaries.iter_mut().for_each(public_run_note);
        if archived {
            return Ok(summaries);
        }
        let listed: Vec<&str> = summaries.iter().filter_map(|s| s["id"].as_str()).collect();
        let with_content: HashSet<String> = sqlx::query_scalar(
            // One index lookup per session, which stops at its first message.
            "SELECT j.value FROM json_each(?) j WHERE EXISTS(SELECT 1 FROM chat
            WHERE session_id=j.value AND role IN ('user','assistant'))",
        )
        .bind(serde_json::to_string(&listed)?)
        .fetch_all(&self.pool)
        .await?
        .into_iter()
        .collect();
        Ok(summaries
            .into_iter()
            .filter(|s| {
                s["main_chat"] == true
                    || s["outside_agent"].is_object()
                    || s["id"]
                        .as_str()
                        .is_some_and(|sid| with_content.contains(sid))
            })
            .collect())
    }

    /// Whether a session holds a public user or assistant message.
    async fn session_has_content(&self, sid: &str) -> Result<bool> {
        let exists: i64 = sqlx::query_scalar(
            "SELECT EXISTS(SELECT 1 FROM chat WHERE session_id=? AND role IN ('user','assistant'))",
        )
        .bind(sid)
        .fetch_one(&self.pool)
        .await?;
        Ok(exists == 1)
    }

    /// A session's first public user message and when it was sent. For a spawned sub-agent
    /// this is the prompt the parent started it with.
    async fn first_user_message(&self, sid: &str, earliest: i64) -> Result<Option<(Value, i64)>> {
        let row = sqlx::query(
            "SELECT content,created_at FROM chat WHERE session_id=? AND role='user' AND seq>=? ORDER BY seq LIMIT 1",
        )
        .bind(sid)
        .bind(earliest)
        .fetch_optional(&self.pool)
        .await?;
        row.map(|row| {
            Ok((
                self.unseal(&row.get::<Vec<u8>, _>("content"))?,
                row.get::<i64, _>("created_at"),
            ))
        })
        .transpose()
    }

    /// The plain facts of every session record (`webagent_storage::revisions::session_facts`):
    /// no record is decrypted while its stored facts match its write counter. `None` when they
    /// cannot be read; callers then decrypt the records as before.
    async fn session_facts(&self) -> Option<Vec<webagent_storage::revisions::SessionFacts>> {
        webagent_storage::revisions::session_facts(
            &self.pool,
            |raw| self.unseal(raw),
            webagent_host_core::now() as i64,
        )
        .await
    }

    /// Session records that count against `max_sessions`: every record not deleted, of an agent
    /// the person can still open ([`within_reach`]).
    async fn live_session_count(&self) -> Result<usize> {
        let mut agents = SessionsPerAgent::new();
        if let Some(facts) = self.session_facts().await {
            count_facts(&mut agents, &facts);
        } else {
            for session in self.list("session:").await? {
                count_record(&mut agents, &session);
            }
        }
        within_reach(self, agents).await
    }

    /// Newest active anonymous conversation for one agent that no message has used yet.
    /// New reuses this draft instead of leaving another blank session behind. Chosen from the
    /// plain session facts; the chosen record is read once to confirm it and take its title.
    async fn reusable_draft_session(&self, agent_id: &str) -> Result<Option<Value>> {
        use webagent_storage::revisions as rev;
        let Some(facts) = self.session_facts().await else {
            return self.reusable_draft_session_decrypting(agent_id).await;
        };
        // Key order, then newest first with the first key winning a tie, as the scan below.
        let mut candidates: Vec<_> = facts
            .iter()
            .filter(|s| {
                s.status.as_deref() == Some("active")
                    && s.agent_id.as_deref().unwrap_or("shared_default") == agent_id
                    && !s.has(rev::FLAG_MAIN_CHAT)
                    && !s.has(rev::UNLISTED)
                    && !s.has(rev::FLAG_CHILD)
                    && s.has(rev::FLAG_AWAITING_MESSAGE)
            })
            .collect();
        candidates.sort_by(|a, b| b.created_at.cmp(&a.created_at));
        for candidate in candidates {
            if self.session_has_content(&candidate.id).await? {
                continue;
            }
            let Some(session) = self.session_record(&candidate.id).await? else {
                return self.reusable_draft_session_decrypting(agent_id).await;
            };
            if !draft_candidate(&session, agent_id)
                || session["created_at"].as_i64().unwrap_or(0) != candidate.created_at
            {
                // Changed since the facts were read: decide from the records themselves.
                return self.reusable_draft_session_decrypting(agent_id).await;
            }
            return Ok(Some(json!({
                "id": candidate.id,
                "agent_id": agent_id,
                "title": session["title"].as_str().unwrap_or("New chat")
            })));
        }
        Ok(None)
    }

    /// [`Self::reusable_draft_session`] from the decrypted records (the fallback).
    async fn reusable_draft_session_decrypting(&self, agent_id: &str) -> Result<Option<Value>> {
        let mut draft: Option<Value> = None;
        let mut newest = i64::MIN;
        for session in self.list("session:").await? {
            if !draft_candidate(&session, agent_id) {
                continue;
            }
            let Some(sid) = session["id"].as_str() else {
                continue;
            };
            let created = session["created_at"].as_i64().unwrap_or(0);
            if created <= newest {
                continue;
            }
            if self.session_has_content(sid).await? {
                continue;
            }
            newest = created;
            draft = Some(json!({
                "id": sid,
                "agent_id": agent_id,
                "title": session["title"].as_str().unwrap_or("New chat")
            }));
        }
        Ok(draft)
    }

    /// Sub-agent sessions of `sid` that are active or archived, as full records, chosen from
    /// the plain session facts (each chosen record is read and checked again).
    async fn spawn_child_sessions(&self, sid: &str) -> Result<Vec<Value>> {
        let child = |s: &Value| {
            s["parent_session_id"] == sid
                && matches!(s["status"].as_str(), Some("active" | "archived"))
        };
        let Some(facts) = self.session_facts().await else {
            return Ok(self
                .list("session:")
                .await?
                .into_iter()
                .filter(child)
                .collect());
        };
        let mut children = Vec::new();
        for fact in facts.iter().filter(|s| {
            s.parent_id.as_deref() == Some(sid)
                && matches!(s.status.as_deref(), Some("active" | "archived"))
        }) {
            if let Some(session) = self.session_record(&fact.id).await? {
                if child(&session) {
                    children.push(session);
                }
            }
        }
        Ok(children)
    }

    async fn erase_unused_hidden_sessions(&self, spare_after: i64, keep: &str) -> Result<usize> {
        use webagent_storage::revisions as rev;
        let Some(facts) = self.session_facts().await else {
            return Ok(0);
        };
        let mut unused = Vec::new();
        for session in facts.into_iter().filter(|s| {
            s.has(rev::FLAG_HIDDEN) && s.status.as_deref() != Some("deleted") && s.id != keep
        }) {
            let used: Option<i64> =
                sqlx::query_scalar("SELECT 1 FROM chat WHERE session_id=? LIMIT 1")
                    .bind(&session.id)
                    .fetch_optional(&self.pool)
                    .await?;
            if used.is_none() {
                // Seconds alone tie for sessions made together, and the facts come in id order (random).
                let order = self
                    .get(&format!("session:{}", session.id))
                    .await?
                    .and_then(|record| record[DESIGNER_ORDER].as_i64())
                    .unwrap_or(session.created_at.saturating_mul(1000));
                unused.push((order, session));
            }
        }
        // Newest first; recent ones are spared up to the cap, so unused sessions cannot pile up. A message to one
        // erased past the cap gets 404, and the page starts a new session keeping the typed text.
        unused.sort_by(|(a, x), (b, y)| b.cmp(a).then_with(|| y.id.cmp(&x.id)));
        let spared = unused
            .iter()
            .take(SPARED_UNUSED)
            .take_while(|(_, s)| s.created_at > spare_after)
            .count();
        unused.drain(..spared);
        let mut erased = 0;
        for (_, session) in unused {
            if erased == 0 {
                self.record_missing_owners().await?;
            }
            self.delete_agent_session(&session.id).await?;
            self.purge_deleted_session(&session.id).await?;
            erased += 1;
        }
        Ok(erased)
    }

    async fn expire_hidden_sessions(&self, now: i64) -> Result<Option<i64>> {
        use webagent_storage::revisions as rev;
        let hidden: Vec<_> = match self.session_facts().await {
            Some(facts) => facts
                .into_iter()
                .filter(|s| s.has(rev::FLAG_HIDDEN))
                .collect(),
            None => self
                .list("session:")
                .await?
                .iter()
                .filter(|s| s["designer_hidden"] == true)
                .filter_map(|s| {
                    let id = s["id"].as_str()?;
                    Some(rev::SessionFacts::of(id, s, None, now))
                })
                .collect(),
        };
        if hidden.iter().any(|s| {
            s.status.as_deref() == Some("deleted")
                || s.created_at.saturating_add(HIDDEN_SESSION_SECONDS) <= now
        }) {
            self.record_missing_owners().await?;
        }
        let mut next = None;
        for session in hidden {
            let due = session.created_at.saturating_add(HIDDEN_SESSION_SECONDS);
            if due > now && session.status.as_deref() != Some("deleted") {
                next = Some(next.map_or(due, |n: i64| n.min(due)));
                continue;
            }
            // Erasing never touches the `turn:` counter docs, so no limit is given back.
            self.delete_agent_session(&session.id).await?;
            self.purge_deleted_session(&session.id).await?;
        }
        Ok(next)
    }

    /// Remove one deleted session's remaining records in one write transaction, after checking
    /// in that transaction that its record is still the deletion tombstone.
    async fn purge_deleted_session(&self, sid: &str) -> Result<bool> {
        let key = format!("session:{sid}");
        let _guard = self.context_gate.write().await;
        let mut tx = self.pool.begin().await?;
        sqlx::query("UPDATE docs SET value=value WHERE key=?")
            .bind(&key)
            .execute(&mut *tx)
            .await?;
        let Some(session) = self.session_record_in(&mut tx, sid).await? else {
            return Ok(false);
        };
        if session["status"] != "deleted" {
            return Ok(false);
        }
        let mut keys = vec![key.clone()];
        keys.extend(
            SESSION_OWNED_PREFIXES
                .iter()
                .map(|prefix| format!("{prefix}:{sid}")),
        );
        for key in &keys {
            sqlx::query("DELETE FROM docs WHERE key=?")
                .bind(key)
                .execute(&mut *tx)
                .await?;
        }
        let mut prefixes = vec!["receipt:session:delete".to_owned()];
        prefixes.extend(SESSION_OWNED_RECEIPTS.iter().map(|p| (*p).to_owned()));
        for prefix in prefixes {
            // A key range (no LIKE): `_` and `%` in ids are not wildcards.
            let start = format!("{prefix}:{sid}:");
            sqlx::query("DELETE FROM docs WHERE key>=? AND key<?")
                .bind(&start)
                .bind(format!("{start}{}", char::MAX))
                .execute(&mut *tx)
                .await?;
        }
        webagent_storage::revisions::forget_session_facts(&mut tx, sid).await?;
        tx.commit().await?;
        Ok(true)
    }

    /// Table-only statistics from this user's public chat and recorded usage.
    /// Pagination bounds payloads; authority is rechecked by the browser handler.
    async fn session_statistics_page(
        &self,
        archived: bool,
        offset: usize,
        limit: usize,
    ) -> Result<(Vec<Value>, Option<usize>)> {
        let summaries = self.ordered_visible_sessions_status(archived).await?;
        let end = offset.saturating_add(limit).min(summaries.len());
        let next = (end < summaries.len()).then_some(end);
        let mut tx = self.pool.begin().await?;
        let mut page = Vec::new();
        for mut summary in summaries.into_iter().skip(offset).take(limit) {
            let sid = summary["id"]
                .as_str()
                .ok_or_else(|| anyhow!("Invalid session ID"))?;
            let (count, last_seq): (i64, i64) = sqlx::query_as(
                "SELECT COUNT(*),COALESCE(MAX(seq),0) FROM chat WHERE session_id=? AND role IN ('user','assistant')")
                .bind(sid).fetch_one(&mut *tx).await?;
            let raw: Option<Vec<u8>> = sqlx::query_scalar("SELECT value FROM docs WHERE key=?")
                .bind(format!("session_usage:{sid}"))
                .fetch_optional(&mut *tx)
                .await?;
            let usage = match raw {
                Some(raw) => webagent_usage::public(&self.unseal(&raw)?),
                None => Value::Null,
            };
            summary["message_count"] = json!(count);
            summary["last_public_seq"] = json!(last_seq);
            summary["usage"] = usage;
            page.push(summary);
        }
        tx.commit().await?;
        Ok((page, next))
    }

    /// Reserve SQLite's writer before reading. Session, event and encrypted retry
    /// receipt commit together; the request key is scoped to this user and session.
    async fn patch_session(&self, sid: &str, patch: &SessionPatch) -> Result<SessionPatchOutcome> {
        if let Err(message) = patch.validate() {
            return Ok(SessionPatchOutcome::Invalid(message));
        }
        let session_key = format!("session:{sid}");
        let receipt_key = format!("receipt:session:patch:{sid}:{}", patch.client_request_id);
        let fingerprint = webagent_configuration::digest(patch);
        let _guard = self.context_gate.write().await;
        // Every early return rolls back at once: a dropped transaction releases its
        // write lock only when sqlx's queued ROLLBACK runs, and a following
        // deferred writer cannot wait for an upgrade.
        let mut tx = self.pool.begin().await?;
        sqlx::query("UPDATE docs SET key=key WHERE key=?")
            .bind(&session_key)
            .execute(&mut *tx)
            .await?;
        if let Some(raw) = sqlx::query_scalar::<_, Vec<u8>>("SELECT value FROM docs WHERE key=?")
            .bind(&receipt_key)
            .fetch_optional(&mut *tx)
            .await?
        {
            let receipt = self.unseal(&raw)?;
            if receipt["digest"] != fingerprint {
                tx.rollback().await?;
                return Ok(SessionPatchOutcome::Conflict(
                    "Request identifier reused with different input",
                ));
            }
            tx.commit().await?;
            return Ok(SessionPatchOutcome::Saved(receipt["result"].clone()));
        }
        let Some(raw) = sqlx::query_scalar::<_, Vec<u8>>("SELECT value FROM docs WHERE key=?")
            .bind(&session_key)
            .fetch_optional(&mut *tx)
            .await?
        else {
            tx.rollback().await?;
            return Ok(SessionPatchOutcome::NotFound);
        };
        let mut session = self.unseal(&raw)?;
        let metadata: SessionMetadata = serde_json::from_value(session.clone())?;
        if metadata.status != SessionStatus::Active
            && !(metadata.status == SessionStatus::Archived && patch.settled_only())
        {
            tx.rollback().await?;
            return Ok(SessionPatchOutcome::Conflict("Session is archived"));
        }
        if metadata.metadata_revision != patch.expected_revision {
            tx.rollback().await?;
            return Ok(SessionPatchOutcome::Conflict(
                "Session metadata revision changed",
            ));
        }
        let mut changed = false;
        if let Some(title) = &patch.title {
            let title = title.trim();
            changed |= metadata.title != title;
            if session["auto_naming"].is_object() && session["auto_naming"]["stage"] != "locked" {
                changed = true;
                session["auto_naming"]["stage"] = json!("locked");
                session["auto_naming"]["claim"] = Value::Null;
                session["auto_naming"]["lease_until"] = json!(0);
                sqlx::query("DELETE FROM docs WHERE key=?")
                    .bind(format!("session_naming:{sid}"))
                    .execute(&mut *tx)
                    .await?;
            }
            session["title"] = json!(title);
        }
        if let Some(pinned) = patch.pinned {
            changed |= metadata.pinned != pinned;
            session["pinned"] = json!(pinned);
        }
        if let Some(settled) = patch.settled {
            if settled
                && session["main_chat"] == true
                && session["main_chat_agent_id"] == session["agent_id"]
            {
                tx.rollback().await?;
                return Ok(SessionPatchOutcome::Conflict("Main Chat cannot be settled"));
            }
            changed |= metadata.settled != settled;
            session["settled"] = json!(settled);
            // The newest unfinished run is the one whose own saves keep this mark until it writes
            // its flag; any newer run clears the mark when it starts.
            session["settled_run_id"] = if settled {
                let live: Option<String> = sqlx::query_scalar(
                    "SELECT id FROM run_index WHERE session_id=? AND status NOT IN ('completed','cancelled','failed') ORDER BY updated_at DESC, id DESC LIMIT 1",
                )
                .bind(sid)
                .fetch_optional(&mut *tx)
                .await?;
                live.map_or(Value::Null, |id| json!(id))
            } else {
                Value::Null
            };
        }
        if let Some(dismissed) = patch.flag_dismissed {
            if session["flag_run_id"].as_str() != patch.flag_run_id.as_deref() {
                tx.rollback().await?;
                return Ok(SessionPatchOutcome::Conflict("Session flag changed"));
            }
            changed |= (session["flag_dismissed"] == true) != dismissed;
            session["flag_dismissed"] = json!(dismissed);
        }
        if changed {
            let Some(revision) = metadata.metadata_revision.checked_add(1) else {
                tx.rollback().await?;
                return Ok(SessionPatchOutcome::Conflict(
                    "Session metadata revision exhausted",
                ));
            };
            session["metadata_revision"] = json!(revision);
            self.write_document(&mut tx, &session_key, &session).await?;
        }
        let summary = self.summary_in(&session)?;
        let result = json!({"session":summary});
        sqlx::query("INSERT INTO docs(key,value) VALUES(?,?)")
            .bind(&receipt_key)
            .bind(self.encode_user_record(&json!({"digest":fingerprint,"result":result}))?)
            .execute(&mut *tx)
            .await?;
        if changed {
            sqlx::query(
                "INSERT INTO events(session_id,kind,payload) VALUES(?, 'session_updated', ?)",
            )
            .bind(sid)
            .bind(self.encode_user_record(&result)?)
            .execute(&mut *tx)
            .await?;
        }
        tx.commit().await?;
        self.context_cache
            .lock()
            .unwrap()
            .invalidate(&self.context_cache_key(sid));
        Ok(SessionPatchOutcome::Saved(result))
    }

    #[cfg(any(test, feature = "test-support"))]
    /// Check the current persisted lifecycle state without trusting a cached run snapshot.
    async fn session_available(&self, sid: &str) -> Result<bool> {
        Ok(self
            .get(&format!("session:{sid}"))
            .await?
            .is_some_and(|session| session["status"] == "active"))
    }

    /// Revoke all durable session work in the lifecycle writer transaction.
    /// Increment run/task fences so old executors cannot publish after unarchive.
    async fn cancel_session_work(
        &self,
        tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
        sid: &str,
    ) -> Result<()> {
        self.cancel_session_followups(tx, sid).await?;
        let ids: Vec<String> = sqlx::query_scalar("SELECT id FROM run_index WHERE session_id=? AND status NOT IN ('completed','cancelled','failed')")
            .bind(sid).fetch_all(&mut **tx).await?;
        for id in ids {
            let key = format!("run:{id}");
            let raw: Vec<u8> = sqlx::query_scalar("SELECT value FROM docs WHERE key=?")
                .bind(&key)
                .fetch_one(&mut **tx)
                .await?;
            let mut run = self.decode_document(tx, &raw).await?;
            // Retain uncertain-effect evidence; deletion never authorizes replay.
            if run["uncertain"] == true
                || (run["pending"]["state"] == "executing"
                    && !webagent_native_catalog::is_read(
                        run["pending"]["name"].as_str().unwrap_or(""),
                    ))
                || webagent_engine::runtime::batch::executing_write::<
                    webagent_native_catalog::tool_execution::NativeActions,
                >(&run)
            {
                run["uncertain"] = json!(true);
                webagent_engine::runtime::batch::mark_uncertain_writes::<
                    webagent_native_catalog::tool_execution::NativeActions,
                >(&mut run);
            }
            run["status"] = json!("cancelled");
            run["error"] = json!("Session not found");
            run["run_revision"] = json!(run["run_revision"]
                .as_u64()
                .unwrap_or(0)
                .checked_add(1)
                .ok_or_else(|| anyhow!("Run revision exhausted"))?);
            let epoch = run["lease_epoch"]
                .as_i64()
                .unwrap_or(0)
                .checked_add(1)
                .ok_or_else(|| anyhow!("Run lease epoch exhausted"))?;
            run["lease_epoch"] = json!(epoch);
            run["generation"] = json!(uuid::Uuid::new_v4().to_string());
            self.write_document(tx, &key, &run).await?;
            self.index_run(tx, &run).await?;
            sqlx::query(
                "UPDATE run_index SET lease_epoch=?,lease_owner=NULL,lease_expires_at=0 WHERE id=?",
            )
            .bind(epoch)
            .bind(&id)
            .execute(&mut **tx)
            .await?;
        }
        let rows = sqlx::query("SELECT key,value FROM docs WHERE (key>='background_task:' AND key<'background_task;') OR (key>='manager_review:' AND key<'manager_review;')")
            .fetch_all(&mut **tx).await?;
        for row in rows {
            let key: String = row.get("key");
            let mut record = self.unseal(&row.get::<Vec<u8>, _>("value"))?;
            if record["session_id"] != sid {
                continue;
            }
            if key.starts_with("background_task:") {
                if record["delivery_run_id"].is_string()
                    || matches!(record["status"].as_str(), Some("cancelled" | "failed"))
                {
                    continue;
                }
                record["status"] = json!("cancelled");
                let revision = record["revision"]
                    .as_i64()
                    .unwrap_or(0)
                    .checked_add(1)
                    .ok_or_else(|| anyhow!("Background revision exhausted"))?;
                record["revision"] = json!(revision);
                record["lease_until"] = json!(0);
                record["claim_id"] = Value::Null;
                sqlx::query(
                    "UPDATE background_task_index SET status='cancelled',revision=? WHERE id=?",
                )
                .bind(revision)
                .bind(record["id"].as_str().unwrap_or(""))
                .execute(&mut **tx)
                .await?;
                sqlx::query("UPDATE docs SET value=? WHERE key=?")
                    .bind(self.seal(&record)?)
                    .bind(&key)
                    .execute(&mut **tx)
                    .await?;
            } else if matches!(
                record["status"].as_str(),
                Some("pending_review" | "reviewing")
            ) {
                if let Some(id) = record["id"].as_str() {
                    crate::review_outcome::refused_in(self, tx, sid, id, &record).await?;
                }
                record["status"] = json!("cancelled");
                record["generation"] = Value::Null;
                self.write_document(tx, &key, &record).await?;
            }
        }
        for key in [
            format!("manager_pending:{sid}"),
            format!("session_naming:{sid}"),
        ] {
            sqlx::query("DELETE FROM docs WHERE key=?")
                .bind(key)
                .execute(&mut **tx)
                .await?;
        }
        Ok(())
    }

    /// Lifecycle, event and encrypted retry receipt commit atomically. History,
    /// pinning, activity, read cursor and agent binding are deliberately retained.
    async fn lifecycle_session(
        &self,
        sid: &str,
        body: &SessionLifecycle,
        unarchive: bool,
    ) -> Result<SessionPatchOutcome> {
        let validation = SessionPatch {
            client_request_id: body.client_request_id.clone(),
            expected_revision: body.expected_revision,
            title: None,
            pinned: Some(false),
            settled: None,
            flag_dismissed: None,
            flag_run_id: None,
        };
        if let Err(message) = validation.validate() {
            return Ok(SessionPatchOutcome::Invalid(message));
        }
        let key = format!("session:{sid}");
        let receipt_key = format!("receipt:session:lifecycle:{sid}:{}", body.client_request_id);
        let fingerprint =
            webagent_configuration::digest(&json!({"body":body,"unarchive":unarchive}));
        let _guard = self.context_gate.write().await;
        let mut tx = self.pool.begin().await?;
        sqlx::query("UPDATE docs SET key=key WHERE key=?")
            .bind(&key)
            .execute(&mut *tx)
            .await?;
        if let Some(raw) = sqlx::query_scalar::<_, Vec<u8>>("SELECT value FROM docs WHERE key=?")
            .bind(&receipt_key)
            .fetch_optional(&mut *tx)
            .await?
        {
            let receipt = self.unseal(&raw)?;
            if receipt["digest"] != fingerprint {
                return Ok(SessionPatchOutcome::Conflict(
                    "Request identifier reused with different input",
                ));
            }
            tx.commit().await?;
            return Ok(SessionPatchOutcome::Saved(receipt["result"].clone()));
        }
        let Some(raw) = sqlx::query_scalar::<_, Vec<u8>>("SELECT value FROM docs WHERE key=?")
            .bind(&key)
            .fetch_optional(&mut *tx)
            .await?
        else {
            return Ok(SessionPatchOutcome::NotFound);
        };
        let mut session = self.unseal(&raw)?;
        if session["main_chat"] == true && session["main_chat_agent_id"] == session["agent_id"] {
            return Ok(SessionPatchOutcome::Conflict("Main Chat cannot be deleted"));
        }
        let metadata: SessionMetadata = serde_json::from_value(session.clone())?;
        if metadata.status == SessionStatus::Deleted {
            return Ok(SessionPatchOutcome::NotFound);
        }
        if metadata.metadata_revision != body.expected_revision {
            return Ok(SessionPatchOutcome::Conflict(
                "Session metadata revision changed",
            ));
        }
        let target = if unarchive { "active" } else { "archived" };
        let changed = session["status"] != target;
        if !unarchive {
            self.cancel_session_work(&mut tx, sid).await?;
            if session["auto_naming"].is_object() {
                session["auto_naming"]["stage"] = json!("locked");
                session["auto_naming"]["claim"] = Value::Null;
                session["auto_naming"]["lease_until"] = json!(0);
            }
        }
        if changed {
            let Some(revision) = metadata.metadata_revision.checked_add(1) else {
                return Ok(SessionPatchOutcome::Conflict(
                    "Session metadata revision exhausted",
                ));
            };
            if !unarchive {
                session["execution_epoch"] = json!(session["execution_epoch"]
                    .as_u64()
                    .unwrap_or(0)
                    .checked_add(1)
                    .ok_or_else(|| anyhow!("Session execution epoch exhausted"))?);
            }
            session["status"] = json!(target);
            session["archived_at"] = if unarchive {
                Value::Null
            } else {
                json!(webagent_host_core::now())
            };
            session["metadata_revision"] = json!(revision);
            self.write_document(&mut tx, &key, &session).await?;
        }
        let result = json!({"session":self.summary_in(&session)?});
        sqlx::query("INSERT INTO docs(key,value) VALUES(?,?)")
            .bind(&receipt_key)
            .bind(self.encode_user_record(&json!({"digest":fingerprint,"result":result}))?)
            .execute(&mut *tx)
            .await?;
        if changed {
            sqlx::query("INSERT INTO events(session_id,kind,payload) VALUES(?,?,?)")
                .bind(sid)
                .bind(if unarchive {
                    "session_unarchived"
                } else {
                    "session_archived"
                })
                .bind(self.encode_user_record(&result)?)
                .execute(&mut *tx)
                .await?;
        }
        tx.commit().await?;
        self.context_cache
            .lock()
            .unwrap()
            .invalidate(&self.context_cache_key(sid));
        Ok(SessionPatchOutcome::Saved(result))
    }

    /// Permanent deletion leaves only an identity tombstone and retry receipt.
    /// Uncertain external jobs retain their independent broker audit/rollback data.
    async fn delete_session(
        &self,
        sid: &str,
        body: &SessionLifecycle,
    ) -> Result<SessionPatchOutcome> {
        let outcome = self.erase_session(sid, body, Erase::Archived).await?;
        // The application database is another file: a repeat of the same request finishes this.
        if matches!(outcome, SessionPatchOutcome::Saved(_)) {
            self.shared_forget_chat(sid).await?;
        }
        Ok(outcome)
    }

    /// Call it before a chat is deleted, without holding a lock: records the plain ownership ids
    /// of every document that has none, so the deletion itself decrypts only what was written
    /// since. One that can't be read stays without them: the deletion reads it again and fails.
    async fn record_missing_owners(&self) -> Result<()> {
        let mut connection = self.pool.acquire().await?;
        let mut missing = webagent_storage::revisions::document_owners(&mut connection).await?;
        drop(connection);
        missing.retain(|(key, owners)| owners.is_none() && !key.starts_with(ACTION_LEDGER));
        for keys in missing.chunks(50) {
            let mut read = Vec::with_capacity(keys.len());
            for (key, _) in keys {
                let raw: Option<Vec<u8>> = sqlx::query_scalar("SELECT value FROM docs WHERE key=?")
                    .bind(key)
                    .fetch_optional(&self.pool)
                    .await?;
                let Some(raw) = raw else { continue };
                match self.unseal(&raw) {
                    Ok(value) => {
                        read.push((key, raw, serde_json::to_string(&DocOwners::of(&value))?))
                    }
                    Err(error) => tracing::warn!(%error, %key, "A record's chat could not be read"),
                }
                // Decrypting is work for the processor: let other tasks run in between.
                tokio::task::yield_now().await;
            }
            // Under the account's lock, as every chat write, so none that reads first fails
            // on this commit; other writers get their turn between two of these.
            let _guard = self.context_gate.write().await;
            let mut tx = self.pool.begin().await?;
            for (key, raw, owners) in &read {
                webagent_storage::revisions::record_unchanged_document_owners(
                    &mut tx, key, raw, owners,
                )
                .await?;
            }
            tx.commit().await?;
        }
        Ok(())
    }

    /// Test-account retention: erases every session whose last message is older than
    /// `before` (Unix seconds), in any status, as an agent deletion would. Plain columns
    /// only decide which (no decryption). Returns how many were erased.
    async fn erase_sessions_idle_before(&self, before: i64) -> Result<u64> {
        let idle: Vec<String> = sqlx::query_scalar(
            "SELECT session_id FROM chat GROUP BY session_id HAVING MAX(created_at)<? LIMIT 50",
        )
        .bind(before)
        .fetch_all(&self.pool)
        .await?;
        if !idle.is_empty() {
            self.record_missing_owners().await?;
        }
        let mut erased = 0;
        for sid in idle {
            if self.get(&format!("session:{sid}")).await?.is_some() {
                self.delete_agent_session(&sid).await?;
                erased += 1;
            }
        }
        Ok(erased)
    }

    /// Agent deletion erases each of its sessions in any status, Main Chat included.
    async fn delete_agent_session(&self, sid: &str) -> Result<()> {
        let Some(session) = self.get(&format!("session:{sid}")).await? else {
            return Ok(());
        };
        let body = SessionLifecycle {
            client_request_id: "agent-delete".into(),
            expected_revision: session["metadata_revision"].as_u64().unwrap_or(0),
        };
        match self.erase_session(sid, &body, Erase::AgentDeletion).await? {
            // This account's chat, deleted now or before: a repeat finishes the other database.
            SessionPatchOutcome::Saved(_) | SessionPatchOutcome::NotFound => {
                self.shared_forget_chat(sid).await
            }
            SessionPatchOutcome::Conflict(message) => Err(anyhow!("{message}")),
            SessionPatchOutcome::Invalid(message) => Err(anyhow!("{message}")),
        }
    }

    async fn erase_session(
        &self,
        sid: &str,
        body: &SessionLifecycle,
        mode: Erase,
    ) -> Result<SessionPatchOutcome> {
        let validation = SessionPatch {
            client_request_id: body.client_request_id.clone(),
            expected_revision: body.expected_revision,
            title: None,
            pinned: Some(false),
            settled: None,
            flag_dismissed: None,
            flag_run_id: None,
        };
        if let Err(message) = validation.validate() {
            return Ok(SessionPatchOutcome::Invalid(message));
        }
        let guard = self.context_gate.write().await;
        let mut tx = self.pool.begin().await?;
        let key = format!("session:{sid}");
        let receipt_key = format!("receipt:session:delete:{sid}:{}", body.client_request_id);
        let fingerprint = webagent_configuration::digest(body);
        sqlx::query("UPDATE docs SET value=value WHERE key=?")
            .bind(&key)
            .execute(&mut *tx)
            .await?;
        if let Some(raw) = sqlx::query_scalar::<_, Vec<u8>>("SELECT value FROM docs WHERE key=?")
            .bind(&receipt_key)
            .fetch_optional(&mut *tx)
            .await?
        {
            let receipt = self.unseal(&raw)?;
            return Ok(if receipt["digest"] == fingerprint {
                SessionPatchOutcome::Saved(receipt["result"].clone())
            } else {
                SessionPatchOutcome::Conflict("Request identifier reused with different input")
            });
        }
        let Some(raw) = sqlx::query_scalar::<_, Vec<u8>>("SELECT value FROM docs WHERE key=?")
            .bind(&key)
            .fetch_optional(&mut *tx)
            .await?
        else {
            return Ok(SessionPatchOutcome::NotFound);
        };
        let session = self.unseal(&raw)?;
        let main_chat =
            session["main_chat"] == true && session["main_chat_agent_id"] == session["agent_id"];
        if main_chat && mode == Erase::Archived {
            return Ok(SessionPatchOutcome::Conflict("Main Chat cannot be deleted"));
        }
        if session["status"] == "deleted" {
            return Ok(SessionPatchOutcome::NotFound);
        }
        if session["metadata_revision"].as_u64() != Some(body.expected_revision) {
            return Ok(SessionPatchOutcome::Conflict(
                "Session metadata revision changed",
            ));
        }
        if session["status"] != "archived" && mode == Erase::Archived {
            return Ok(SessionPatchOutcome::Conflict(
                "Archive the session before deleting it",
            ));
        }
        self.cancel_session_work(&mut tx, sid).await?;
        let mut ids: Vec<String> =
            sqlx::query_scalar("SELECT id FROM run_index WHERE session_id=?")
                .bind(sid)
                .fetch_all(&mut *tx)
                .await?;
        let message_ids: Vec<String> =
            sqlx::query_scalar("SELECT run_id FROM chat WHERE session_id=? AND role='user'")
                .bind(sid)
                .fetch_all(&mut *tx)
                .await?;
        // Explicit key namespaces plus sealed ownership; never substring-match an ID. The
        // ownership ids of a document are kept in plain form (`doc_owner`), dropped by any later
        // write of it. `record_missing_owners` read most of them before the caller took a lock,
        // so only documents written since are decrypted here.
        let mut documents = Vec::new();
        for (candidate, stored) in webagent_storage::revisions::document_owners(&mut tx).await? {
            // Action ledger records outlive their session: they document what was done.
            if candidate == key || candidate.starts_with(ACTION_LEDGER) {
                continue;
            }
            let owners = match stored.and_then(|text| serde_json::from_str::<DocOwners>(&text).ok())
            {
                Some(owners) => owners,
                None => {
                    let raw: Vec<u8> = sqlx::query_scalar("SELECT value FROM docs WHERE key=?")
                        .bind(&candidate)
                        .fetch_one(&mut *tx)
                        .await?;
                    let owners = DocOwners::of(&self.unseal(&raw)?);
                    webagent_storage::revisions::record_document_owners(
                        &mut tx,
                        &candidate,
                        &serde_json::to_string(&owners)?,
                    )
                    .await?;
                    owners
                }
            };
            documents.push((candidate, owners));
        }
        // Undo retains audited runs outside the active index. Delete their recovery data too.
        for (candidate, owners) in &documents {
            if !candidate.starts_with("run:") || !owners.sessions.iter().any(|owner| owner == sid) {
                continue;
            }
            let raw: Vec<u8> = sqlx::query_scalar("SELECT value FROM docs WHERE key=?")
                .bind(candidate)
                .fetch_one(&mut *tx)
                .await?;
            let record = self.unseal(&raw)?;
            if record["session_id"] == sid {
                if let Some(id) = record["id"].as_str() {
                    if !ids.iter().any(|known| known == id) {
                        ids.push(id.into());
                    }
                }
            }
        }
        for id in &ids {
            for table in [
                "recovery_input",
                "loop_commands",
                "loop_events",
                "publication_outbox",
            ] {
                sqlx::query(&format!("DELETE FROM {table} WHERE run_id=?"))
                    .bind(id)
                    .execute(&mut *tx)
                    .await?;
            }
        }
        let run_ids: HashSet<&str> = ids.iter().map(String::as_str).collect();
        let mut named: HashSet<String> = SESSION_OWNED_PREFIXES
            .iter()
            .map(|prefix| format!("{prefix}:{sid}"))
            .collect();
        for id in &message_ids {
            named.insert(format!("message_attachments:{id}"));
            named.insert(format!("message_meta:{id}"));
        }
        for id in &ids {
            named
                .extend(["message_meta", "run", "run_view"].map(|prefix| format!("{prefix}:{id}")));
        }
        let mut receipts: Vec<String> = SESSION_OWNED_RECEIPTS
            .iter()
            .map(|prefix| format!("{prefix}:{sid}:"))
            .collect();
        receipts.extend(ids.iter().map(|id| format!("receipt:run:{id}:")));
        let mut uncertain_effects = Vec::new();
        let mut removed = Vec::new();
        let mut upload_bytes = 0u64;
        for (candidate, owners) in documents {
            let of_run = |id: &Option<String>| id.as_deref().is_some_and(|id| run_ids.contains(id));
            let owned = owners.sessions.iter().any(|owner| owner == sid)
                || (candidate.starts_with("receipt:session:")
                    && owners.result_id.as_deref() == Some(sid))
                || named.contains(&candidate)
                || receipts.iter().any(|prefix| candidate.starts_with(prefix))
                || of_run(&owners.result_run_id)
                || (candidate.starts_with("receipt:") && of_run(&owners.result_id))
                || (candidate.starts_with("messaging_route:")
                    && owners.route_sessions.iter().any(|owner| owner == sid));
            if owned {
                if candidate.starts_with("run:") || candidate.starts_with("attachment:") {
                    let raw: Vec<u8> = sqlx::query_scalar("SELECT value FROM docs WHERE key=?")
                        .bind(&candidate)
                        .fetch_one(&mut *tx)
                        .await?;
                    let record = self.unseal(&raw)?;
                    if candidate.starts_with("run:") && record["uncertain"] == true {
                        uncertain_effects.push(json!({"run_id":record["id"],"pending":record["pending"],"batch":record["batch"]}));
                    }
                    if candidate.starts_with("attachment:") {
                        upload_bytes =
                            upload_bytes.saturating_add(record["bytes"].as_u64().unwrap_or(0));
                    }
                }
                sqlx::query("DELETE FROM docs WHERE key=?")
                    .bind(&candidate)
                    .execute(&mut *tx)
                    .await?;
                removed.push(candidate);
            }
        }
        if upload_bytes > 0 {
            if let Some(raw) = sqlx::query_scalar::<_, Vec<u8>>(
                "SELECT value FROM docs WHERE key='attachment_quota'",
            )
            .fetch_optional(&mut *tx)
            .await?
            {
                let mut quota = self.unseal(&raw)?;
                quota["bytes"] = json!(quota["bytes"]
                    .as_u64()
                    .unwrap_or(0)
                    .saturating_sub(upload_bytes));
                self.write_document(&mut tx, "attachment_quota", &quota)
                    .await?;
            }
            if let Some(agent) = session["agent_id"].as_str() {
                let agent_quota = webagent_files::agent_quota_key(agent);
                webagent_files::repository::subtract_quota(
                    self,
                    &mut tx,
                    &agent_quota,
                    upload_bytes,
                )
                .await?;
                removed.push(agent_quota);
            }
        }
        // Background tables are lazily initialized; deletion must also work without any tasks.
        let has_background:i64=sqlx::query_scalar("SELECT COUNT(*) FROM sqlite_master WHERE type='table' AND name='background_task_index'").fetch_one(&mut *tx).await?;
        if has_background != 0 {
            sqlx::query("DELETE FROM background_task_delivery WHERE id IN (SELECT id FROM background_task_index WHERE session_id=?)").bind(sid).execute(&mut *tx).await?;
            sqlx::query("DELETE FROM background_task_index WHERE session_id=?")
                .bind(sid)
                .execute(&mut *tx)
                .await?;
        }
        sqlx::query("DELETE FROM chat_context_boundaries WHERE message_id IN (SELECT id FROM chat WHERE session_id=?)").bind(sid).execute(&mut *tx).await?;
        // Artifacts the agent produced go with their session.
        let has_artifacts: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM sqlite_master WHERE type='table' AND name='session_artifacts'",
        )
        .fetch_one(&mut *tx)
        .await?;
        if has_artifacts != 0 {
            sqlx::query("DELETE FROM session_artifacts WHERE session_id=?")
                .bind(sid)
                .execute(&mut *tx)
                .await?;
        }
        for table in [
            "chat",
            "interactions",
            "events",
            "reasoning_cleanup",
            "run_index",
            "activity_summaries",
            "activity_summary_marks",
            "person_requests",
            "outside_messages",
            "outside_calls",
            "people_messages",
            "people_reads",
        ] {
            sqlx::query(&format!("DELETE FROM {table} WHERE session_id=?"))
                .bind(sid)
                .execute(&mut *tx)
                .await?;
        }
        sqlx::query("DELETE FROM activity_boundaries WHERE interaction_seq NOT IN (SELECT seq FROM interactions)").execute(&mut *tx).await?;
        let Some(revision) = body.expected_revision.checked_add(1) else {
            return Ok(SessionPatchOutcome::Conflict(
                "Session metadata revision exhausted",
            ));
        };
        let tombstone = with_session_metadata(
            &json!({"id":sid,"agent_id":session["agent_id"],"status":"deleted",
            "title":"","metadata_revision":revision,"execution_epoch":session["execution_epoch"],
            "uncertain_effects":uncertain_effects,"deleted_at":webagent_host_core::now()}),
            None,
        )?;
        // Bypass prepare_session_document only for this lifecycle-owned tombstone.
        sqlx::query("UPDATE docs SET value=? WHERE key=?")
            .bind(self.encode_user_record(&tombstone)?)
            .bind(&key)
            .execute(&mut *tx)
            .await?;
        let result = json!({"id":sid,"deleted":true});
        self.write_document(
            &mut tx,
            &receipt_key,
            &json!({"digest":fingerprint,"result":result}),
        )
        .await?;
        tx.commit().await?;
        self.context_cache
            .lock()
            .unwrap()
            .invalidate(&self.context_cache_key(sid));
        // The gate is not re-entrant: nothing below may run under it (#599).
        drop(guard);
        // Its runs' slots go back now; with their records gone, only the left-behind release
        // (after its wait) could find them, and until then they hold places in every line.
        if let Err(error) = self.release_session_slots(sid).await {
            tracing::warn!(%error, "Run slots of a deleted chat not given back");
        }
        self.remove_blobs(removed.iter().filter_map(|k| k.strip_prefix("attachment:")));
        Ok(SessionPatchOutcome::Saved(result))
    }
    /// Read one session's public metadata.
    async fn session_read_summary(&self, sid: &str) -> Result<Value> {
        let session = self
            .session_record(sid)
            .await?
            .ok_or(sqlx::Error::RowNotFound)?;
        self.summary_in(&session)
    }
    /// Check under the caller's write transaction, never a cached snapshot.
    async fn require_active_session(
        &self,
        tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
        sid: &str,
    ) -> Result<()> {
        webagent_chat::session::require_active_session(self, tx, sid).await
    }
}

/// A session's run-error note as every reader may see it. Notes written before they were made
/// public (broker task stream-notice-detail) can hold a raw, operator-only cause; they are shown
/// as the public text without rewriting the stored record.
fn public_run_note(summary: &mut Value) {
    if summary["flag_source"] != "system"
        || !matches!(summary["flag"].as_str(), Some("error" | "stopped"))
    {
        return;
    }
    if let Some(note) = summary["notification"].as_str() {
        let public = webagent_engine::runtime::failure::public_note(note);
        if public != note {
            summary["notification"] = Value::String(public.to_owned());
        }
    }
}

#[cfg(test)]
mod public_run_note_tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn only_raw_system_error_notes_are_replaced() {
        let mut raw = json!({"flag":"error","flag_source":"system",
            "notification":"Invalid workflow policy; administrator review required"});
        public_run_note(&mut raw);
        assert_eq!(
            raw["notification"],
            webagent_engine::runtime::failure::NEEDS_ADMIN
        );
        for note in [
            json!({"flag":"stopped","flag_source":"system","notification":"Cancelled by user"}),
            json!({"flag":"complete","flag_source":"agent","notification":"Build audit passed"}),
            json!({"flag":"error","flag_source":"system",
                "notification":"The model did not answer; a retry is scheduled"}),
        ] {
            let mut kept = note.clone();
            public_run_note(&mut kept);
            assert_eq!(kept, note);
        }
    }
}
