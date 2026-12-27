//! Transactional transcript rewind and independent history snapshots.
//! Removed rows remain in the encrypted request receipt; executable runs are never cloned.
use super::session::SessionPatchOutcome;
use super::*;
use crate::session::FollowupQueueStoreExt;
use crate::session_messaging::SessionMessagingStoreExt;
use std::collections::{HashMap, HashSet};
use webagent_files_host_storage::AttachmentStoreExt;

pub use webagent_chat::history::{remap_attachment_references, HistoryRequest};
/// Store methods of this file as a root-local extension trait (root split S1): the root's
/// `Store` can become a plain alias of the storage handle once no inherent impl remains.
#[allow(async_fn_in_trait)]
pub trait ConversationHistoryStoreExt {
    async fn conversation_history(
        &self,
        sid: &str,
        body: &HistoryRequest,
        fork: Option<(Value, Value, usize)>,
    ) -> Result<SessionPatchOutcome>;
}
impl ConversationHistoryStoreExt for Store {
    // doc: message-policy#undo
    // doc: message-policy#fork
    /// Atomically fork a bounded independent history or archive Undo removals, with receipt replay and stale-history fences.
    async fn conversation_history(
        &self,
        sid: &str,
        body: &HistoryRequest,
        fork: Option<(Value, Value, usize)>,
    ) -> Result<SessionPatchOutcome> {
        use SessionPatchOutcome::*;
        if body.client_request_id.is_empty()
            || body.client_request_id.len() > 128
            || body.client_request_id.trim() != body.client_request_id
            || body.client_request_id.chars().any(char::is_control)
            || body.message_id.is_empty()
            || body.message_id.len() > 256
            || body.expected_last_seq < 1
        {
            return Ok(Invalid("Invalid history request"));
        }
        let forking = fork.is_some();
        if !forking {
            self.background_index().await?;
        }
        let session_key = format!("session:{sid}");
        let receipt_key = format!("receipt:session:history:{sid}:{}", body.client_request_id);
        let fingerprint = webagent_configuration::digest(&json!({"body":body,"fork":forking}));
        let _guard = self.context_gate.write().await;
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
                return Ok(Conflict("Request identifier reused with different input"));
            }
            return Ok(Saved(receipt["result"].clone()));
        }
        let Some(raw) = sqlx::query_scalar::<_, Vec<u8>>("SELECT value FROM docs WHERE key=?")
            .bind(&session_key)
            .fetch_optional(&mut *tx)
            .await?
        else {
            return Ok(NotFound);
        };
        let mut session = self.unseal(&raw)?;
        if session["status"] != "active" {
            return Ok(Conflict("Session is archived"));
        }
        let last: i64 =
            sqlx::query_scalar("SELECT COALESCE(MAX(seq),0) FROM chat WHERE session_id=?")
                .bind(sid)
                .fetch_one(&mut *tx)
                .await?;
        if last != body.expected_last_seq {
            return Ok(Conflict("Conversation changed; reload before retrying"));
        }
        let Some(target) =
            sqlx::query("SELECT seq,run_id,role,content FROM chat WHERE session_id=? AND id=?")
                .bind(sid)
                .bind(&body.message_id)
                .fetch_optional(&mut *tx)
                .await?
        else {
            return Ok(NotFound);
        };
        let target_seq: i64 = target.get("seq");
        let target_run: String = target.get("run_id");
        if forking && body.message_id.starts_with("after_stop:") {
            return Ok(Invalid(
                "This text arrived after a stop and the model never saw it; fork from an earlier reply",
            ));
        }
        if target.get::<String, _>("role") != if forking { "assistant" } else { "user" } {
            return Ok(Invalid(
                "Undo requires a user message; fork requires an assistant message",
            ));
        }
        if !forking && body.stop {
            // "Stop and undo": the runs and background tasks were stopped before this
            // transaction; queued messages are cancelled with the undo, and finished task
            // results that were never delivered are dropped with the history they belong to.
            self.cancel_session_followups(&mut tx, sid).await?;
            sqlx::query("INSERT OR IGNORE INTO background_task_delivery(id,run_id) SELECT id,'undo' FROM background_task_index WHERE session_id=? AND status='completed'")
                .bind(sid).execute(&mut *tx).await?;
        }
        let mut source_queue = self.queue_read_tx(&mut tx, sid).await?;
        if !forking {
            if source_queue["entries"]
                .as_array()
                .unwrap()
                .iter()
                .any(|entry| {
                    matches!(
                        entry["status"].as_str(),
                        Some("pending" | "reviewing" | "held")
                    )
                })
            {
                return Ok(Conflict("Cancel or deliver queued messages before undoing"));
            }
            if source_queue["entries"]
                .as_array()
                .unwrap()
                .iter()
                .any(|entry| entry["message_id"] == body.message_id)
            {
                return Ok(Conflict(
                    "A followup belongs to a combined delivery; undo its original message instead",
                ));
            }
            let unresolved:i64=sqlx::query_scalar("SELECT COUNT(*) FROM run_index WHERE session_id=? AND status NOT IN ('completed','cancelled','failed')")
                .bind(sid).fetch_one(&mut *tx).await?;
            let pending: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM docs WHERE key=?")
                .bind(format!("manager_pending:{sid}"))
                .fetch_one(&mut *tx)
                .await?;
            let quiet = serde_json::to_string(&body.quiet_tasks)?;
            let background:i64=sqlx::query_scalar("SELECT COUNT(*) FROM background_task_index b WHERE session_id=? AND b.id NOT IN (SELECT value FROM json_each(?)) AND (status IN ('queued','running') OR (status='completed' AND NOT EXISTS (SELECT 1 FROM background_task_delivery d WHERE d.id=b.id)))")
                .bind(sid).bind(quiet).fetch_one(&mut *tx).await?;
            if body.stop && pending > 0 {
                return Ok(Conflict("Decide the message review before undoing"));
            }
            if unresolved + pending + background > 0 {
                return Ok(Conflict(
                    "Resolve the existing run, message review and background tasks before undoing",
                ));
            }
        }
        let chats=sqlx::query("SELECT seq,id,run_id,role,content,created_at FROM chat WHERE session_id=? ORDER BY seq")
            .bind(sid).fetch_all(&mut *tx).await?;
        let items=sqlx::query("SELECT i.seq,i.run_id,i.step,i.item,i.created_at,b.boundary_item_id FROM interactions i LEFT JOIN activity_boundaries b ON b.interaction_seq=i.seq WHERE i.session_id=? ORDER BY i.seq")
            .bind(sid).fetch_all(&mut *tx).await?;
        let mut archive = json!({});
        let result;
        let mut touched = vec![session_key.clone()];
        if let Some((mut child, mode, max_sessions)) = fork {
            // The same count as every other session limit: deleted and hidden Designer sessions left out.
            let count = self.live_session_count_on(&mut tx).await?;
            if count >= max_sessions {
                return Ok(Conflict("Session limit reached"));
            }
            let cutoff: Option<i64> = sqlx::query_scalar(
                "SELECT through_seq FROM chat_context_boundaries WHERE message_id=?",
            )
            .bind(&body.message_id)
            .fetch_optional(&mut *tx)
            .await?;
            // Legacy terminal publications have an exact whole-run boundary. Never guess a partial boundary from timestamps.
            let cutoff=match cutoff {
                Some(seq)=>seq,
                None if body.message_id==format!("assistant:{target_run}")=>items.iter().filter(|r|r.get::<String,_>("run_id")==target_run).map(|r|r.get::<i64,_>("seq")).max().unwrap_or(0),
                None=>return Ok(Conflict("This older progress message has no recorded fork boundary; select a final reply")),
            };
            let id = child["id"]
                .as_str()
                .ok_or_else(|| anyhow!("Invalid child session"))?
                .to_owned();
            child["title"] = json!(format!(
                "Fork: {}",
                session["title"].as_str().unwrap_or("New chat")
            )
            .chars()
            .take(120)
            .collect::<String>());
            child["forked_from"] =
                json!({"session_id":sid,"message_id":body.message_id,"through_seq":target_seq});
            child["auto_naming"] = json!({"version":1,"stage":"locked"});
            child["conversation_privacy"] = match session["conversation_privacy"].as_str() {
                Some("operator_reviewable") => json!("operator_reviewable"),
                _ => json!("private"),
            };
            for field in [
                "operator_joined",
                "staff_closed",
                webagent_chat::help::SHOWN,
            ] {
                child.as_object_mut().unwrap().remove(field);
            }
            // Nobody else is in the copy; whoever wrote what it copies stays named in it.
            webagent_access::chat_people::forked(&mut child);
            let admitted_batches: HashSet<String> = items
                .iter()
                .filter(|row| row.get::<i64, _>("seq") <= cutoff)
                .filter_map(|row| {
                    row.get::<String, _>("step")
                        .strip_prefix("followup:")
                        .map(str::to_owned)
                })
                .collect();
            let mut copied_followups = Vec::new();
            let mut copied_bytes = 0u64;
            let mut copied_agent = None;
            let mut attachment_map = HashMap::new();
            let mut run_map = HashMap::new();
            let mut message_map = HashMap::new();
            let mut excluded_runs = HashSet::new();
            for row in chats
                .iter()
                .filter(|r| r.get::<i64, _>("seq") <= target_seq)
            {
                let followup = source_queue["entries"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .find(|entry| entry["message_id"] == row.get::<String, _>("id"));
                if followup.is_some_and(|entry| {
                    entry["status"] != "delivered"
                        || !entry["batch_id"]
                            .as_str()
                            .is_some_and(|batch| admitted_batches.contains(batch))
                }) {
                    continue;
                }
                let old: String = row.get("run_id");
                let rid = run_map
                    .entry(old.clone())
                    .or_insert_with(webagent_host_core::uuid)
                    .clone();
                let mid = webagent_host_core::uuid();
                message_map.insert(row.get::<String, _>("id"), mid.clone());
                // Forked history preserves author attribution and permanent context exclusions.
                // No queued message inherits dispatch eligibility in the independent child.
                let old_mid: String = row.get("id");
                for (old_key, new_key) in [
                    (format!("message_meta:{old}"), format!("message_meta:{rid}")),
                    (
                        format!("message_meta:{old_mid}"),
                        format!("message_meta:{mid}"),
                    ),
                ] {
                    if let Some(raw) =
                        sqlx::query_scalar::<_, Vec<u8>>("SELECT value FROM docs WHERE key=?")
                            .bind(&old_key)
                            .fetch_optional(&mut *tx)
                            .await?
                    {
                        let mut metadata = self.unseal(&raw)?;
                        if metadata["context_eligible"] == false || metadata["queued"] == true {
                            excluded_runs.insert(old.clone());
                            metadata["context_eligible"] = json!(false);
                        }
                        metadata["queued"] = json!(false);
                        metadata["session_id"] = json!(id);
                        // The copy has no review of its own to look the result up in.
                        let review: Option<Vec<u8>> =
                            sqlx::query_scalar("SELECT value FROM docs WHERE key=?")
                                .bind(format!("manager_review:{old}"))
                                .fetch_optional(&mut *tx)
                                .await?;
                        let review = review.map(|raw| self.unseal(&raw)).transpose()?;
                        if let Some(review) = review {
                            if review["not_reviewed"] == true {
                                metadata["not_reviewed"] = json!(true);
                            } else if review["status"] == "acceptable" {
                                metadata["reviewed"] = json!(true);
                            }
                        }
                        self.write_document(&mut tx, &new_key, &metadata).await?;
                    }
                }
                if let Some(entry) = followup {
                    copied_followups.push((entry.clone(), rid.clone(), mid.clone()));
                }
                sqlx::query("INSERT INTO chat(id,session_id,run_id,role,content,created_at) VALUES(?,?,?,?,?,?)")
                    .bind(&mid).bind(&id).bind(&rid).bind(row.get::<String,_>("role"))
                    .bind(row.get::<Vec<u8>,_>("content")).bind(row.get::<i64,_>("created_at")).execute(&mut *tx).await?;
                if row.get::<String, _>("role") == "user" {
                    if let Some(raw) =
                        sqlx::query_scalar::<_, Vec<u8>>("SELECT value FROM docs WHERE key=?")
                            .bind(format!("message_attachments:{old}"))
                            .fetch_optional(&mut *tx)
                            .await?
                    {
                        let mut files = self.unseal(&raw)?;
                        if let Some(files) = files.as_array_mut() {
                            for file in files {
                                let aid = file["id"]
                                    .as_str()
                                    .ok_or_else(|| anyhow!("Invalid attachment reference"))?;
                                let raw: Vec<u8> =
                                    sqlx::query_scalar("SELECT value FROM docs WHERE key=?")
                                        .bind(format!("attachment:{aid}"))
                                        .fetch_one(&mut *tx)
                                        .await?;
                                let mut record = self.unseal(&raw)?;
                                if record["session_id"] != sid {
                                    return Err(anyhow!("Attachment session mismatch"));
                                }
                                copied_bytes = copied_bytes.checked_add(record["bytes"].as_u64().unwrap_or(0)).ok_or_else(|| anyhow!("Attachment byte count exceeds machine accounting range"))?;
                                let old_aid = aid.to_owned();
                                let aid = webagent_host_core::uuid();
                                copied_agent = record["agent_id"].as_str().map(str::to_owned);
                                // The copy gets its own file name, sharing the bytes on disk.
                                self.link_blob(&old_aid, &aid)?;
                                attachment_map.insert(old_aid, aid.clone());
                                record["id"] = json!(aid);
                                record["session_id"] = json!(id);
                                record["run_id"] = json!(rid);
                                file["id"] = json!(aid);
                                self.write_document(&mut tx, &format!("attachment:{aid}"), &record)
                                    .await?;
                            }
                        }
                        self.write_document(&mut tx, &format!("message_attachments:{rid}"), &files)
                            .await?;
                    }
                }
            }
            if copied_bytes > 0 {
                let used = sqlx::query_scalar::<_, Vec<u8>>("SELECT value FROM docs WHERE key=?")
                    .bind("attachment_quota")
                    .fetch_optional(&mut *tx)
                    .await?
                    .map(|raw| self.unseal(&raw))
                    .transpose()?
                    .and_then(|value| value["bytes"].as_u64())
                    .unwrap_or(0);
                let total = used.checked_add(copied_bytes).ok_or_else(|| {
                    anyhow!("Attachment byte count exceeds machine accounting range")
                })?;
                self.write_document(&mut tx, "attachment_quota", &json!({"bytes":total}))
                    .await?;
                touched.push("attachment_quota".into());
                if let Some(agent) = copied_agent {
                    let key = webagent_files::agent_quota_key(&agent);
                    let used =
                        sqlx::query_scalar::<_, Vec<u8>>("SELECT value FROM docs WHERE key=?")
                            .bind(&key)
                            .fetch_optional(&mut *tx)
                            .await?
                            .map(|raw| self.unseal(&raw))
                            .transpose()?
                            .and_then(|value| value["bytes"].as_u64())
                            .unwrap_or(0);
                    self.write_document(
                        &mut tx,
                        &key,
                        &json!({"bytes":used.saturating_add(copied_bytes)}),
                    )
                    .await?;
                    touched.push(key);
                }
            }
            let selected: Vec<_> = items
                .iter()
                .filter(|r| r.get::<i64, _>("seq") <= cutoff)
                .filter(|r| !excluded_runs.contains(&r.get::<String, _>("run_id")))
                .collect();
            let outputs: HashSet<String> = selected
                .iter()
                .map(|r| self.unseal(&r.get::<Vec<u8>, _>("item")))
                .collect::<Result<Vec<_>>>()?
                .iter()
                .filter(|v| v["type"] == "function_call_output")
                .filter_map(|v| v["call_id"].as_str().map(str::to_owned))
                .collect();
            let mut boundaries = HashMap::new();
            for row in selected {
                let mut item = self.unseal(&row.get::<Vec<u8>, _>("item"))?;
                remap_attachment_references(&mut item, &attachment_map);
                // A fork never inherits an outstanding tool dispatch or an approval.
                if item["type"] == "function_call"
                    && !outputs.contains(item["call_id"].as_str().unwrap_or(""))
                {
                    continue;
                }
                let old: String = row.get("run_id");
                let rid = run_map.entry(old).or_insert_with(webagent_host_core::uuid);
                self.insert_interaction(&mut tx, &id, rid, &row.get::<String, _>("step"), &item)
                    .await?;
                let seq: i64 =
                    sqlx::query_scalar("SELECT MAX(seq) FROM interactions WHERE session_id=?")
                        .bind(&id)
                        .fetch_one(&mut *tx)
                        .await?;
                if let Some(anchor) = row
                    .get::<Option<String>, _>("boundary_item_id")
                    .and_then(|anchor| message_map.get(&anchor))
                {
                    sqlx::query(
                        "UPDATE activity_boundaries SET boundary_item_id=? WHERE interaction_seq=?",
                    )
                    .bind(anchor)
                    .bind(seq)
                    .execute(&mut *tx)
                    .await?;
                } else {
                    sqlx::query("DELETE FROM activity_boundaries WHERE interaction_seq=?")
                        .bind(seq)
                        .execute(&mut *tx)
                        .await?;
                }
                boundaries.insert(row.get::<i64, _>("seq"), seq);
            }
            let messages = message_map.clone();
            for (old, mid) in message_map {
                let old_boundary: Option<i64> = sqlx::query_scalar(
                    "SELECT through_seq FROM chat_context_boundaries WHERE message_id=?",
                )
                .bind(&old)
                .fetch_optional(&mut *tx)
                .await?;
                let seq = match old_boundary {
                    Some(seq) => seq.min(cutoff),
                    None => {
                        let old_run = chats
                            .iter()
                            .find(|row| row.get::<String, _>("id") == old)
                            .map(|row| row.get::<String, _>("run_id"))
                            .ok_or_else(|| anyhow!("Missing copied message"))?;
                        // Preserve each legacy final's own cut, not the selected later reply's cut.
                        // Unknown legacy progress remains unavailable for a nested fork.
                        if old != format!("assistant:{old_run}") {
                            continue;
                        }
                        items
                            .iter()
                            .filter(|row| row.get::<String, _>("run_id") == old_run)
                            .map(|row| row.get::<i64, _>("seq"))
                            .max()
                            .unwrap_or(0)
                            .min(cutoff)
                    }
                };
                let through = boundaries
                    .iter()
                    .filter(|(old, _)| **old <= seq)
                    .max_by_key(|(old, _)| **old)
                    .map(|(_, seq)| *seq)
                    .unwrap_or(0);
                sqlx::query(
                    "INSERT INTO chat_context_boundaries(message_id,through_seq) VALUES(?,?)",
                )
                .bind(mid)
                .bind(through)
                .execute(&mut *tx)
                .await?;
            }
            // Historical delivery status is copied without review templates or executable authority.
            if !copied_followups.is_empty() {
                let mut child_queue = json!({"schema_version":1,"session_id":id,"revision":0,
                    "held":false,"reason":null,"entries":[]});
                for (entry, rid, mid) in copied_followups {
                    let mut context = entry["context_content"].clone();
                    remap_attachment_references(&mut context, &attachment_map);
                    let files =
                        sqlx::query_scalar::<_, Vec<u8>>("SELECT value FROM docs WHERE key=?")
                            .bind(format!("message_attachments:{rid}"))
                            .fetch_optional(&mut *tx)
                            .await?
                            .map(|raw| self.unseal(&raw))
                            .transpose()?
                            .unwrap_or_else(|| json!([]));
                    let consumer = entry["consuming_run_id"]
                        .as_str()
                        .and_then(|run| run_map.get(run))
                        .cloned();
                    child_queue["entries"].as_array_mut().unwrap().push(json!({
                        "id":rid,"message_id":mid,"session_id":id,"agent_id":child["agent_id"],
                        "revision":0,"choice":"steer","status":"delivered","review_status":"acceptable",
                        "content":entry["content"],"context_content":context,"attachments":files,"agent_message":entry["agent_message"],
                        "consuming_run_id":consumer,"batch_id":entry["batch_id"]}));
                }
                self.queue_write_tx(&mut tx, &mut child_queue).await?;
                touched.push(format!("followup_queue:{id}"));
            }
            // The fork keeps answering on the original's mode and model choice.
            let mode = match self
                .history_doc(&mut tx, &format!("session_mode:{sid}"))
                .await?
            {
                Some(parent) => json!({"execution_mode":parent["execution_mode"],"revision":0}),
                None => mode,
            };
            if let Some(controls) = self
                .history_doc(&mut tx, &format!("session_chat_controls:{sid}"))
                .await?
            {
                self.write_document(
                    &mut tx,
                    &format!("session_chat_controls:{id}"),
                    &json!({"entry_id":controls["entry_id"],"effort":controls["effort"],"revision":0}),
                )
                .await?;
            }
            // Requests sharing a beginning share the provider's cache key (subscription).
            child["cache_key"] = match session["cache_key"].as_str() {
                Some(key) => json!(key),
                None => json!(sid),
            };
            // The original's summary covers history the fork keeps: it starts from it, so its
            // request begins as the original's did and no second fold is needed.
            let through = session["checkpoint_through"].as_i64().unwrap_or(0);
            let copied_through = boundaries
                .iter()
                .filter(|(old, _)| **old <= through)
                .map(|(_, seq)| *seq)
                .max()
                .filter(|_| through > 0 && through <= cutoff);
            if let Some(child_through) = copied_through {
                let record = self
                    .history_doc(&mut tx, &format!("session_checkpoint:{sid}"))
                    .await?
                    .filter(|record| record["checkpoint_through"] == session["checkpoint_through"]);
                let mut input = record.as_ref().unwrap_or(&session)["checkpoint_input"].clone();
                remap_attachment_references(&mut input, &attachment_map);
                child["checkpoint_through"] = json!(child_through);
                child.as_object_mut().unwrap().remove("checkpoint_input");
                self.write_document(
                    &mut tx,
                    &format!("session_checkpoint:{id}"),
                    &json!({"session_id":id,"checkpoint_input":input,"checkpoint_through":child_through}),
                )
                .await?;
            }
            // The fork's first call reads this record to judge whether the original's cache
            // carries over (engine `cache_estimate::history_change`).
            let mut cache = self
                .history_doc(&mut tx, &format!("model_cache:{sid}"))
                .await?
                .unwrap_or_else(|| json!({}));
            cache["history_change"] = json!("fork");
            cache["checkpoint_reset"] = json!(through > 0 && copied_through.is_none());
            cache["at_latest"] = json!(target_seq == last);
            self.write_document(&mut tx, &format!("model_cache:{id}"), &cache)
                .await?;
            // The task list as it stood at the fork point.
            let at = chats
                .iter()
                .find(|row| row.get::<i64, _>("seq") == target_seq)
                .map_or(0, |row| row.get::<i64, _>("created_at"));
            let note = format!(
                "Carried over from \"{}\" at the fork point: that chat owns this work and may have done it since; here it is read-only history. Put work the user asks of this chat in a new section.",
                session["title"].as_str().unwrap_or("the original chat")
            );
            self.task_list_rewind(
                &mut tx,
                sid,
                &id,
                &messages,
                (target_seq, at),
                (json!({"history":"fork","from":sid}), &note),
            )
            .await?;
            self.write_document(&mut tx, &format!("session:{id}"), &child)
                .await?;
            self.write_document(&mut tx, &format!("session_mode:{id}"), &mode)
                .await?;
            touched.push(format!("session:{id}"));
            self.stage_notification(
                &mut tx,
                &format!("created:{id}"),
                "session.created",
                &id,
                None,
                None,
            )
            .await?;
            result = json!({"session_id":id,"title":child["title"],"agent_id":child["agent_id"]});
        } else {
            let mut removed: HashSet<String> = chats
                .iter()
                .filter(|r| r.get::<i64, _>("seq") >= target_seq)
                .map(|r| r.get("run_id"))
                .collect();
            // Continue and failed runs can add private context without publishing a chat row.
            // Rewind those later runs too, otherwise the next model call still sees undone work.
            let cutoff = items
                .iter()
                .filter(|row| removed.contains(&row.get::<String, _>("run_id")))
                .map(|row| row.get::<i64, _>("seq"))
                .min();
            if let Some(cutoff) = cutoff {
                removed.extend(
                    items
                        .iter()
                        .filter(|row| row.get::<i64, _>("seq") >= cutoff)
                        .map(|row| row.get::<String, _>("run_id")),
                );
            }
            let later: Vec<String> = sqlx::query_scalar("SELECT id FROM run_index WHERE session_id=? AND enqueue_seq >= (SELECT enqueue_seq FROM run_index WHERE id=? AND session_id=?)")
                .bind(sid).bind(&target_run).bind(sid).fetch_all(&mut *tx).await?;
            removed.extend(later);
            let mut archived_chat = Vec::new();
            let mut archived_items = Vec::new();
            for row in chats
                .iter()
                .filter(|r| r.get::<i64, _>("seq") >= target_seq)
            {
                archived_chat.push(json!({"seq":row.get::<i64,_>("seq"),"id":row.get::<String,_>("id"),"run_id":row.get::<String,_>("run_id"),"role":row.get::<String,_>("role"),"content":self.unseal(&row.get::<Vec<u8>,_>("content"))?,"created_at":row.get::<i64,_>("created_at")}));
            }
            for row in items
                .iter()
                .filter(|r| removed.contains(&r.get::<String, _>("run_id")))
            {
                archived_items.push(json!({"seq":row.get::<i64,_>("seq"),"run_id":row.get::<String,_>("run_id"),"step":row.get::<String,_>("step"),"item":self.unseal(&row.get::<Vec<u8>,_>("item"))?,"created_at":row.get::<i64,_>("created_at")}));
            }
            // Issue reports the undone turns wrote stop waiting for Send (docs/issue-reporting.md);
            // a sub-agent's wait in its main chat's list.
            let root = match docs::read(&mut tx, &format!("core_spawn_origin:{sid}")).await? {
                Some(raw) => self.decode_document(&mut tx, &raw).await?["root_session_id"]
                    .as_str()
                    .map(str::to_owned),
                None => None,
            };
            let consent_key = format!("issue_consent:{}", root.as_deref().unwrap_or(sid));
            if let Some(raw) = docs::read(&mut tx, &consent_key).await? {
                let list = self.decode_document(&mut tx, &raw).await?;
                let kept = webagent_issue_reporting::consent::without_runs(
                    Some(list.clone()),
                    &removed,
                    webagent_host_core::now() as i64,
                )
                .unwrap_or_else(|| json!({"items": []}));
                if kept != list {
                    self.write_document(&mut tx, &consent_key, &kept).await?;
                    touched.push(consent_key);
                }
            }
            for rid in removed {
                let key = format!("run:{rid}");
                if let Some(raw) =
                    sqlx::query_scalar::<_, Vec<u8>>("SELECT value FROM docs WHERE key=?")
                        .bind(&key)
                        .fetch_optional(&mut *tx)
                        .await?
                {
                    let mut run = self.decode_document(&mut tx, &raw).await?;
                    run["history_removed"] = json!(true);
                    run["history_removed_status"] = run["status"].clone();
                    if run["status"] == "failed" {
                        run["status"] = json!("cancelled");
                    }
                    run["run_revision"] = json!(run["run_revision"]
                        .as_u64()
                        .unwrap_or(0)
                        .checked_add(1)
                        .ok_or_else(|| anyhow!("Run revision exhausted"))?);
                    self.write_document(&mut tx, &key, &run).await?;
                    touched.push(key);
                }
                sqlx::query("DELETE FROM run_index WHERE id=? AND session_id=?")
                    .bind(&rid)
                    .bind(sid)
                    .execute(&mut *tx)
                    .await?;
                sqlx::query("DELETE FROM activity_boundaries WHERE interaction_seq IN (SELECT seq FROM interactions WHERE session_id=? AND run_id=?)").bind(sid).bind(&rid).execute(&mut *tx).await?;
                sqlx::query("DELETE FROM interactions WHERE session_id=? AND run_id=?")
                    .bind(sid)
                    .bind(&rid)
                    .execute(&mut *tx)
                    .await?;
            }
            // Undone runs and messages change group counts: stored summaries rebuild lazily.
            for table in ["activity_summaries", "activity_summary_marks"] {
                sqlx::query(&format!("DELETE FROM {table} WHERE session_id=?"))
                    .bind(sid)
                    .execute(&mut *tx)
                    .await?;
            }
            sqlx::query("DELETE FROM chat_context_boundaries WHERE message_id IN (SELECT id FROM chat WHERE session_id=? AND seq>=?)").bind(sid).bind(target_seq).execute(&mut *tx).await?;
            sqlx::query("DELETE FROM chat WHERE session_id=? AND seq>=?")
                .bind(sid)
                .bind(target_seq)
                .execute(&mut *tx)
                .await?;
            // A compaction checkpoint covering undone interactions holds undone text: rebuild
            // from retained durable interactions. One that ends before them stays, with the
            // provider's cache of the request it begins.
            let through = session["checkpoint_through"].as_i64().unwrap_or(0);
            let first_removed = archived_items
                .iter()
                .filter_map(|item| item["seq"].as_i64())
                .min();
            let checkpoint_reset = through > 0 && first_removed.is_some_and(|seq| through >= seq);
            if checkpoint_reset || through == 0 {
                session["checkpoint_input"] = json!([]);
                session["checkpoint_through"] = json!(0);
                sqlx::query("DELETE FROM docs WHERE key=?")
                    .bind(format!("session_checkpoint:{sid}"))
                    .execute(&mut *tx)
                    .await?;
            }
            // The next call reads this to judge whether the cache survived (engine
            // `cache_estimate::history_change`); a keep-alive ping must not resend undone turns.
            let mut cache = self
                .history_doc(&mut tx, &format!("model_cache:{sid}"))
                .await?
                .unwrap_or_else(|| json!({}));
            cache["history_change"] = json!("undo");
            cache["checkpoint_reset"] = json!(checkpoint_reset);
            self.write_document(&mut tx, &format!("model_cache:{sid}"), &cache)
                .await?;
            // The chat's Auto-plus record goes too: no counts from undone work, and the chat
            // is back on Auto (docs/auto-plus.md). So does the tool-result list's own record.
            for key in [
                "keep_alive",
                "keep_alive_request",
                "keep_alive_visit",
                "auto_plus",
                "session_projection",
            ] {
                sqlx::query("DELETE FROM docs WHERE key=?")
                    .bind(format!("{key}:{sid}"))
                    .execute(&mut *tx)
                    .await?;
            }
            session["tool_context_state"] = Value::Null;
            session["tool_result_projection"] = Value::Null;
            session["tool_result_projection_mark"] = Value::Null;
            session["history_revision"] = json!(session["history_revision"]
                .as_u64()
                .unwrap_or(0)
                .checked_add(1)
                .ok_or_else(|| anyhow!("History revision exhausted"))?);
            // A reader holding the earlier revision then catches up from this message alone.
            webagent_chat::history::record_history_cut(&mut session, target_seq);
            session["metadata_revision"] = json!(session["metadata_revision"]
                .as_u64()
                .unwrap_or(0)
                .checked_add(1)
                .ok_or_else(|| anyhow!("Session metadata revision exhausted"))?);
            session["auto_naming"] = json!({"version":1,"stage":"locked"});
            sqlx::query("DELETE FROM docs WHERE key=?")
                .bind(format!("session_naming:{sid}"))
                .execute(&mut *tx)
                .await?;
            // Undo changes history identity without unloading permanent selections.
            self.reset_context_asset_layouts(&mut tx, sid).await?;
            self.write_document(&mut tx, &session_key, &session).await?;
            let retained_messages: HashSet<String> = chats
                .iter()
                .filter(|row| row.get::<i64, _>("seq") < target_seq)
                .map(|row| row.get("id"))
                .collect();
            let removed_followups: Vec<Value> = source_queue["entries"]
                .as_array()
                .unwrap()
                .iter()
                .filter(|entry| {
                    !entry["message_id"]
                        .as_str()
                        .is_some_and(|mid| retained_messages.contains(mid))
                })
                .cloned()
                .collect();
            if !removed_followups.is_empty() {
                source_queue["entries"]
                    .as_array_mut()
                    .unwrap()
                    .retain(|entry| {
                        entry["message_id"]
                            .as_str()
                            .is_some_and(|mid| retained_messages.contains(mid))
                    });
                self.queue_write_tx(&mut tx, &mut source_queue).await?;
            }
            let kept: HashMap<String, String> = retained_messages
                .iter()
                .map(|mid| (mid.clone(), mid.clone()))
                .collect();
            let at = chats
                .iter()
                .find(|row| row.get::<i64, _>("seq") == target_seq)
                .map_or(0, |row| row.get::<i64, _>("created_at") - 1);
            self.task_list_rewind(
                &mut tx,
                sid,
                sid,
                &kept,
                (target_seq - 1, at),
                (
                    json!({"history":"undo"}),
                    "Restored to the undo point: work done after it may still exist in the workspace, so check before redoing it.",
                ),
            )
            .await?;
            archive = json!({"chat":archived_chat,"interactions":archived_items,"followups":removed_followups});
            result = json!({"session_id":sid,"text":self.unseal(&target.get::<Vec<u8>,_>("content"))?,"messages_removed":archive["chat"].as_array().map(Vec::len)});
        }
        self.write_document(
            &mut tx,
            &receipt_key,
            &json!({"session_id":sid,"digest":fingerprint,"result":result,"archive":archive}),
        )
        .await?;
        sqlx::query("INSERT INTO events(session_id,kind,payload) VALUES(?,?,?)")
            .bind(sid)
            .bind(if forking {
                "session_forked"
            } else {
                "session_updated"
            })
            .bind(self.encode_user_record(&result)?)
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        self.context_cache
            .lock()
            .unwrap()
            .invalidate(&self.context_cache_key(sid));
        Ok(Saved(result))
    }
}
