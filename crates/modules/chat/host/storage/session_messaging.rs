//! Atomic cross-session queue admission and owner-controlled route revocation.
use super::*;
use crate::store::participation::ParticipationStoreExt;
use crate::store::session::ChatSessionStoreExt;
use crate::store::session::FollowupQueueStoreExt;
use anyhow::bail;
use webagent_access_host_storage::AccessPolicyStore;
/// Store methods of this file as a root-local extension trait (root split S1): the root's
/// `Store` can become a plain alias of the storage handle once no inherent impl remains.
pub(crate) trait SessionMessagingStoreExt {
    async fn live_session_count_on(&self, connection: &mut sqlx::SqliteConnection)
        -> Result<usize>;
    async fn messaging_commit(
        &self,
        source: &str,
        run: &Value,
        pending: &Value,
        entry: Value,
        docs: Vec<(String, Value)>,
        created: &Value,
        receipt_key: &str,
        input_digest: &str,
        result: &Value,
        remember: &Value,
    ) -> Result<()>;
    fn notice_attachments(link: &Value) -> Vec<Value>;
    async fn require_spawn_capacity(
        &self,
        tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
        source: &str,
        limits: &Value,
    ) -> Result<()>;
    async fn validate_agent_delivery_tx(
        &self,
        tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
        e: &Value,
    ) -> Result<()>;
    async fn cancel_agent_delivery(&self, sid: &str, id: &str, revision: u64) -> Result<()>;
    async fn revoke_messaging_route(
        &self,
        source: &str,
        target: &str,
        revision: u64,
        request: &str,
    ) -> Result<Value>;
    /// Stage one background notice for the parent when a run of a session armed for notices ends or waits on an
    /// approval. It shares the run save transaction, so every committed outcome keeps its notice.
    async fn stage_session_notice(
        &self,
        tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
        run: &Value,
    ) -> Result<()>;
}
impl SessionMessagingStoreExt for Store {
    /// [`Store::live_session_count`] on the caller's connection only (here the commit's own
    /// transaction), so the count needs no second account connection.
    async fn live_session_count_on(
        &self,
        connection: &mut sqlx::SqliteConnection,
    ) -> Result<usize> {
        let now = i64::try_from(webagent_host_core::now()).unwrap_or(i64::MAX);
        if let Some((facts, _)) =
            webagent_storage::revisions::read_session_facts(connection, |raw| self.unseal(raw), now)
                .await
        {
            return Ok(facts
                .iter()
                .filter(|s| s.status.as_deref() != Some("deleted"))
                .count());
        }
        let mut live = 0;
        for raw in webagent_storage::docs::scan(connection, "session:").await? {
            if self.decode_document(connection, &raw).await?["status"] != "deleted" {
                live += 1;
            }
        }
        Ok(live)
    }

    /// Commit an authorized send and optional new session in the owner's user transaction.
    async fn messaging_commit(
        &self,
        source: &str,
        run: &Value,
        pending: &Value,
        entry: Value,
        docs: Vec<(String, Value)>,
        created: &Value,
        receipt_key: &str,
        input_digest: &str,
        result: &Value,
        remember: &Value,
    ) -> Result<()> {
        let _guard = self.context_gate.write().await;
        let mut tx = self.pool.begin().await?;
        sqlx::query("UPDATE docs SET key=key WHERE key=?")
            .bind(format!("session:{source}"))
            .execute(&mut *tx)
            .await?;
        if let Some(raw) = sqlx::query_scalar::<_, Vec<u8>>("SELECT value FROM docs WHERE key=?")
            .bind(receipt_key)
            .fetch_optional(&mut *tx)
            .await?
        {
            let r = self.unseal(&raw)?;
            if r["digest"] != input_digest {
                bail!("Message identity conflict");
            }
            return Ok(());
        }
        self.require_active_session(&mut tx, source).await?;
        let raw: Vec<u8> = sqlx::query_scalar("SELECT value FROM docs WHERE key=?")
            .bind(format!("run:{}", run["id"].as_str().unwrap()))
            .fetch_one(&mut *tx)
            .await?;
        let current = self.decode_document(&mut tx, &raw).await?;
        if current["generation"] != run["generation"]
            || current["status"] != "running"
            || current["run_revision"] != run["run_revision"]
        {
            bail!("Sender execution changed");
        }
        self.require_participation(&mut tx, run).await?;
        self.followup_lease_guard(&mut tx, run, &current).await?;
        let target = entry["session_id"].as_str().unwrap();
        if !created.is_null() {
            self.require_spawn_capacity(&mut tx, source, &entry["agent_message"]["spawn_limits"])
                .await?;
            let exists: i64 = sqlx::query_scalar("SELECT count(*) FROM docs WHERE key=?")
                .bind(format!("session:{target}"))
                .fetch_one(&mut *tx)
                .await?;
            if exists != 0 {
                bail!("Destination already exists");
            }
            // On this transaction's connection: a second one could never come from a
            // one-wide account pool while this transaction holds it.
            let sessions = self.live_session_count_on(&mut tx).await?;
            let access = self
                .live_access(self.current_user_id(), entry["agent_id"].as_str().unwrap())
                .await?;
            if sessions >= access.max_sessions() as usize {
                bail!("Session limit reached");
            }

            sqlx::query(
                "INSERT INTO events(session_id,kind,payload) VALUES(?,'session_created',?)",
            )
            .bind(target)
            .bind(self.encode_user_record(created)?)
            .execute(&mut *tx)
            .await?;
        }
        let mut touched = docs.iter().map(|(k, _)| k.clone()).collect::<Vec<_>>();
        for (k, v) in docs {
            self.write_document(&mut tx, &k, &v).await?;
        }
        self.require_active_session(&mut tx, target).await?;
        if !created.is_null() {
            self.stage_notification(
                &mut tx,
                &format!("created:{target}"),
                "session.created",
                target,
                None,
                None,
            )
            .await?;
        }
        self.validate_agent_delivery_tx(&mut tx, &entry).await?;
        let mut q = self.queue_read_tx(&mut tx, target).await?;
        if q["entries"]
            .as_array()
            .unwrap()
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
            bail!("Followup queue is full");
        }
        if let Some(k) = entry["messaging_route"]["key"].as_str() {
            let raw: Vec<u8> = sqlx::query_scalar("SELECT value FROM docs WHERE key=?")
                .bind(k)
                .fetch_one(&mut *tx)
                .await?;
            let r = self.unseal(&raw)?;
            if r["revoked"] == true || r["revision"] != entry["messaging_route"]["revision"] {
                bail!("Route changed");
            }
        }
        let id = entry["id"].as_str().unwrap();
        if q["entries"]
            .as_array()
            .unwrap()
            .iter()
            .any(|e| e["id"] == id)
        {
            bail!("Message identity already exists");
        }
        let exists: i64 = sqlx::query_scalar("SELECT count(*) FROM chat WHERE id=?")
            .bind(format!("user:{id}"))
            .fetch_one(&mut *tx)
            .await?;
        if exists != 0 {
            bail!("Message identity already exists");
        }
        let meta = json!({"author_id":self.current_user_id(),"author_name":format!("Message from {} · {}",entry["agent_message"]["source_agent_id"].as_str().unwrap_or("agent"),entry["agent_message"]["source_title"].as_str().unwrap_or("conversation")),"message_kind":"agent_message","agent_message":entry["agent_message"],"context_eligible":false,"queued":true,"context_content":entry["context_content"]});
        touched.push(format!("message_meta:{id}"));
        self.write_document(&mut tx, &format!("message_meta:{id}"), &meta)
            .await?;
        self.insert_chat(&mut tx, target, id, "user", &entry["content"])
            .await?;
        q["entries"].as_array_mut().unwrap().push(entry.clone());
        self.queue_write_tx(&mut tx, &mut q).await?;
        if remember.is_object() {
            let k = remember["key"].as_str().unwrap();
            let raw: Option<Vec<u8>> = sqlx::query_scalar("SELECT value FROM docs WHERE key=?")
                .bind(k)
                .fetch_optional(&mut *tx)
                .await?;
            let revision = raw
                .map(|v| self.unseal(&v))
                .transpose()?
                .map(|r| r["revision"].as_u64().unwrap_or(0))
                .unwrap_or(0)
                + 1;
            let mut grant = remember.clone();
            grant["revision"] = json!(revision);
            self.write_document(&mut tx, k, &grant).await?;
        }
        self.write_document(
            &mut tx,
            receipt_key,
            &json!({"digest":input_digest,"result":result}),
        )
        .await?;
        if pending["name"] == "delegate_to_agent" {
            let key = format!("module_state:core_ui:{source}");
            let previous: Option<Vec<u8>> =
                sqlx::query_scalar("SELECT value FROM docs WHERE key=?")
                    .bind(&key)
                    .fetch_optional(&mut *tx)
                    .await?;
            let revision = previous
                .map(|v| self.unseal(&v))
                .transpose()?
                .and_then(|v| v["revision"].as_u64())
                .unwrap_or(0)
                + 1;
            let request = json!({"revision":revision,"state":{"request_id":webagent_configuration::digest(&json!([source,run["id"],pending["id"]])),"actor_id":self.current_user_id(),"agent_id":entry["agent_id"],"destination":"handoff","target_session_id":target,"session_id":source,"expires_at":webagent_host_core::now()+120}});
            sqlx::query("INSERT INTO docs(key,value) VALUES(?,?) ON CONFLICT(key) DO UPDATE SET value=excluded.value").bind(&key).bind(self.seal(&request)?).execute(&mut *tx).await?;
            touched.push(key);
        }
        tx.commit().await?;
        self.context_cache
            .lock()
            .unwrap()
            .invalidate(&self.context_cache_key(target));
        let mut keys = touched;
        keys.extend([format!("session:{target}"), receipt_key.to_owned()]);
        if let Some(k) = remember["key"].as_str() {
            keys.push(k.to_owned());
        }
        Ok(())
    }
    /// The image captures of a finished reply, bounded for a notice row.
    fn notice_attachments(link: &Value) -> Vec<Value> {
        link["files"]
            .as_array()
            .map(|files| {
                files
                .iter()
                .filter(|file| file["preview"] == true)
                .filter(|file| {
                    file["media_type"]
                        .as_str()
                        .is_some_and(|kind| kind.starts_with("image/"))
                })
                .take(4)
                .map(|file| {
                    json!({"id":file["id"],"name":file["name"],"media_type":file["media_type"]})
                })
                .collect()
            })
            .unwrap_or_default()
    }

    /// Capacity is checked under the same SQLite writer as child creation, including competing loop processes.
    async fn require_spawn_capacity(
        &self,
        tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
        source: &str,
        limits: &Value,
    ) -> Result<()> {
        webagent_chat::messaging::require_spawn_capacity(self, tx, source, limits).await
    }
    /// Recheck owner-plane source, recipient mode and route inside the consuming writer transaction.
    async fn validate_agent_delivery_tx(
        &self,
        tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
        e: &Value,
    ) -> Result<()> {
        if !e["agent_message"].is_object() {
            return Ok(());
        }
        let b = &e["agent_message"];
        for (agent, revision) in [
            ("source_agent_id", "source_access_revision"),
            ("target_agent_id", "target_access_revision"),
        ] {
            let access = self
                .live_access(
                    self.current_user_id(),
                    b[agent]
                        .as_str()
                        .ok_or_else(|| anyhow!("Delegation agent missing"))?,
                )
                .await?;
            if !access.admitted() || json!(access.revision) != b[revision] {
                bail!("Delegation access changed");
            }
        }
        let source = b["source_session_id"]
            .as_str()
            .ok_or_else(|| anyhow!("Source missing"))?;
        self.require_active_session(tx, source).await?;
        for (sid, expected) in [
            (source, &b["source_agent_id"]),
            (
                b["target_session_id"].as_str().unwrap_or(""),
                &b["target_agent_id"],
            ),
        ] {
            let raw: Vec<u8> = sqlx::query_scalar("SELECT value FROM docs WHERE key=?")
                .bind(format!("session:{sid}"))
                .fetch_one(&mut **tx)
                .await?;
            let s = self.unseal(&raw)?;
            let epoch = if sid == source {
                &b["source_execution_epoch"]
            } else {
                &b["target_execution_epoch"]
            };
            if s["agent_id"] != *expected
                || json!(s["execution_epoch"].as_u64().unwrap_or(0)) != *epoch
            {
                bail!("Session agent or lifecycle changed");
            }
        }
        let raw: Option<Vec<u8>> = sqlx::query_scalar("SELECT value FROM docs WHERE key=?")
            .bind(format!(
                "session_mode:{}",
                b["target_session_id"].as_str().unwrap()
            ))
            .fetch_optional(&mut **tx)
            .await?;
        let mode = raw
            .map(|v| self.unseal(&v))
            .transpose()?
            .unwrap_or_else(webagent_engine::runtime::policy::default_session_mode);
        if mode != b["target_mode_raw"] {
            bail!("Recipient mode changed");
        }
        if let Some(k) = e["messaging_route"]["key"].as_str() {
            let raw: Vec<u8> = sqlx::query_scalar("SELECT value FROM docs WHERE key=?")
                .bind(k)
                .fetch_one(&mut **tx)
                .await?;
            let r = self.unseal(&raw)?;
            if r["revoked"] == true || r["revision"] != e["messaging_route"]["revision"] {
                bail!("Route revoked");
            }
        }
        Ok(())
    }
    /// Cancel a delivery whose messaging authority or recipient was withdrawn.
    async fn cancel_agent_delivery(&self, sid: &str, id: &str, revision: u64) -> Result<()> {
        let mut tx = self.pool.begin().await?;
        self.queue_reserve(&mut tx, sid).await?;
        let mut q = self.queue_read_tx(&mut tx, sid).await?;
        if let Some(e) = q["entries"].as_array_mut().unwrap().iter_mut().find(|e| {
            e["id"] == id
                && e["revision"] == revision
                && e["agent_message"].is_object()
                && matches!(e["status"].as_str(), Some("pending" | "reviewing" | "held"))
        }) {
            e["status"] = json!("cancelled");
            e["choice"] = json!("cancel");
            e["revision"] = json!(revision + 1);
            e["review_status"] = json!("cancelled");
            e["reason"] = json!("Messaging authority or recipient changed");
            self.legacy_message_meta(&mut tx, e, false).await?;
            self.queue_write_tx(&mut tx, &mut q).await?;
        }
        tx.commit().await?;
        Ok(())
    }
    /// Revision-fenced revocation and its retry receipt share the owner transaction.
    async fn revoke_messaging_route(
        &self,
        source: &str,
        target: &str,
        revision: u64,
        request: &str,
    ) -> Result<Value> {
        let key = format!("messaging_route:{source}:{target}");
        let receipt = format!("receipt:messaging_route:{source}:{request}");
        let signature = json!([target, revision]);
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
            let r = self.unseal(&raw)?;
            if r["signature"] != signature {
                bail!("Route request reused");
            }
            return Ok(r["result"].clone());
        }
        self.require_active_session(&mut tx, source).await?;
        let raw: Vec<u8> = sqlx::query_scalar("SELECT value FROM docs WHERE key=?")
            .bind(&key)
            .fetch_one(&mut *tx)
            .await?;
        let mut r = self.unseal(&raw)?;
        if r["revision"] != revision {
            bail!("Route revision changed");
        }
        r["revoked"] = json!(true);
        r["revision"] = json!(revision + 1);
        self.write_document(&mut tx, &key, &r).await?;
        self.write_document(
            &mut tx,
            &receipt,
            &json!({"signature":signature,"result":r}),
        )
        .await?;
        tx.commit().await?;
        Ok(r)
    }
    /// Stage one background notice for the parent when a run of a session armed for notices ends or waits on an
    /// approval. It shares the run save transaction, so every committed outcome keeps its notice.
    async fn stage_session_notice(
        &self,
        tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
        run: &Value,
    ) -> Result<()> {
        let Some(notice) = webagent_notifications::staging::run_notice(run)? else {
            return Ok(());
        };
        let sid = &notice.session_id;
        let Some(raw) = sqlx::query_scalar::<_, Vec<u8>>("SELECT value FROM docs WHERE key=?")
            .bind(format!("session:{sid}"))
            .fetch_optional(&mut **tx)
            .await?
        else {
            return Ok(());
        };
        let session = self.unseal(&raw)?;
        let Some(parent) = session["parent_session_id"]
            .as_str()
            .or(session["notify_session_id"].as_str())
        else {
            return Ok(());
        };
        let marker = format!(
            "{}{parent}:{}",
            webagent_chat::messaging::NOTICE_PREFIX,
            notice.event_key
        );
        let sent = format!("receipt:background_notice:{}", notice.event_key);
        let known: i64 = sqlx::query_scalar("SELECT count(*) FROM docs WHERE key IN (?,?)")
            .bind(&marker)
            .bind(&sent)
            .fetch_one(&mut **tx)
            .await?;
        if known > 0 {
            return Ok(());
        }
        // A run that ends early still reports any partial reply it wrote.
        let reply = if notice.status != "waiting_approval" {
            let raw:Option<Vec<u8>>=sqlx::query_scalar("SELECT content FROM chat WHERE session_id=? AND run_id=? AND role='assistant' ORDER BY seq DESC LIMIT 1").bind(sid).bind(&notice.run_id).fetch_optional(&mut **tx).await?;
            raw.map(|v| self.unseal(&v))
                .transpose()?
                .and_then(|v| v.as_str().map(|t| t.chars().take(4000).collect::<String>()))
                .map(Value::from)
                .unwrap_or(Value::Null)
        } else {
            Value::Null
        };
        // The child's own captures travel with the notice, so the parent can show them
        // instead of only linking to the session that holds them.
        let attachments =
            match sqlx::query_scalar::<_, Vec<u8>>("SELECT value FROM docs WHERE key=?")
                .bind(format!("reply_attachments:{}", notice.run_id))
                .fetch_optional(&mut **tx)
                .await?
            {
                Some(raw) => self
                    .unseal(&raw)
                    .map(|link| Self::notice_attachments(&link))
                    .unwrap_or_default(),
                None => Vec::new(),
            };
        let spawn = session["parent_session_id"] == parent;
        let record = json!({"key":marker,"event_key":notice.event_key,"session_id":parent,
   "source":if spawn {"sub_agent"} else {"session"},"child_session_id":sid,"child_title":session["title"],
   "child_agent_id":session["agent_id"],"spawn":session["parent_session_id"]==parent,"status":notice.status,"run_id":notice.run_id,
   "reply":reply,"attachments":attachments,"tool":if notice.status=="waiting_approval"{run["pending"]["name"].clone()}else{Value::Null},"reason":end_reason(run),"created_at":webagent_host_core::now()});
        self.write_document(tx, &marker, &record).await
    }
}

/// The run's own end reason, bounded, for a run that did not complete. Run errors are
/// already user-visible status text, never tool arguments or credentials.
fn end_reason(run: &Value) -> Value {
    match (run["status"].as_str(), run["error"].as_str()) {
        (Some("completed" | "waiting_approval"), _) | (_, None) => Value::Null,
        (_, Some(error)) => Value::from(error.chars().take(300).collect::<String>()),
    }
}

#[cfg(test)]
mod core_spawn_tests {
    use super::*;
    use crate::store::session::SessionMessagingStoreExt;
    #[tokio::test]
    async fn transaction_capacity_counts_queued_children_and_frees_settled_slots() {
        let (_root, app) = crate::runtime_tests::fixture_uninitialized().await;
        app.store
            .put(
                "receipt:agent_message:parent:first",
                &json!({"result":{"session_created":true,"session_id":"child"}}),
            )
            .await
            .unwrap();
        app.store.put("followup_queue:child",&json!({"schema_version":1,"session_id":"child","revision":0,"held":false,"entries":[{"status":"pending"}]})).await.unwrap();
        let limits = json!({"depth":0,"max_depth":2,"max_children":1,"max_active":1});
        {
            let mut tx = app.store.pool.begin().await.unwrap();
            assert!(app
                .store
                .require_spawn_capacity(&mut tx, "parent", &limits)
                .await
                .is_err());
        }
        app.store.put("followup_queue:child",&json!({"schema_version":1,"session_id":"child","revision":1,"held":false,"entries":[]})).await.unwrap();
        {
            let mut tx = app.store.pool.begin().await.unwrap();
            assert!(app
                .store
                .require_spawn_capacity(&mut tx, "parent", &limits)
                .await
                .is_ok());
        }
        let mut nested = limits.clone();
        nested["depth"] = json!(1);
        {
            let mut tx = app.store.pool.begin().await.unwrap();
            assert!(app
                .store
                .require_spawn_capacity(&mut tx, "parent", &nested)
                .await
                .is_err());
        }
        nested["depth"] = json!(3);
        {
            let mut tx = app.store.pool.begin().await.unwrap();
            assert!(app
                .store
                .require_spawn_capacity(&mut tx, "parent", &nested)
                .await
                .is_err());
        }
    }
}

#[cfg(test)]
mod notice_tests {
    use super::*;

    /// A notice carries the reply's image captures, bounded, and nothing that is not one.
    #[test]
    fn a_notice_carries_bounded_image_captures() {
        let link = json!({"files":[
            {"id":"a","name":"desktop.png","media_type":"image/png","preview":true},
            {"id":"b","name":"phone.png","media_type":"image/png","preview":true},
            {"id":"c","name":"notes.txt","media_type":"text/plain","preview":true},
            {"id":"d","name":"raw.png","media_type":"image/png","preview":false},
            {"id":"e","name":"3.png","media_type":"image/png","preview":true},
            {"id":"f","name":"4.png","media_type":"image/png","preview":true},
            {"id":"g","name":"5.png","media_type":"image/png","preview":true}
        ]});
        let files =
            <Store as crate::store::session::SessionMessagingStoreExt>::notice_attachments(&link);
        assert_eq!(files.len(), 4, "bounded to four captures");
        assert_eq!(files[0]["id"], "a");
        assert!(files.iter().all(|file| file["media_type"] == "image/png"));
        assert!(
            <Store as crate::store::session::SessionMessagingStoreExt>::notice_attachments(
                &json!({"files":[]})
            )
            .is_empty()
        );
    }
}
