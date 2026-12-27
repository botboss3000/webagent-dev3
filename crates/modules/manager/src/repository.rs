//! Durable review transitions. Only acceptance creates model context and an agent run.
use crate::runtime::now;
use crate::{
    storage::{RecordEffects, Repository},
    Verdict,
};
use anyhow::{anyhow, Result};
use serde_json::{json, Value};
/// What withdrawing a held message did (`withdraw_manager_review`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Withdrawal {
    /// No review of that id in this store.
    Absent,
    /// Someone who neither sent the message nor owns the chat's store.
    Refused,
    /// Cancelled while held: no run will ever start for it.
    Withdrawn,
    /// Accepted first: its run exists under the same id, so the ordinary run cancel stops it.
    Admitted,
    /// Already decided another way (`unacceptable`, `review_error`, `cancelled`).
    Finished(String),
}
impl<E: RecordEffects> Repository<'_, E> {
    /// The sender (or the owner of the store the chat lives in, `owner`) withdraws a message still held for review.
    /// It locks the review row as `finish_manager_review` does and clears the status, generation and session pointer,
    /// so a verdict that loses the race finds nothing to admit; one that won it has already made the run.
    pub fn withdraw_manager_review<'s>(
        &'s self,
        id: &'s str,
        actor: &'s str,
        owner: bool,
    ) -> impl std::future::Future<Output = Result<Withdrawal>> + Send + 's {
        async move {
            let key = format!("manager_review:{id}");
            let mut tx = self.pool.begin().await?;
            sqlx::query("UPDATE docs SET value=value WHERE key=?")
                .bind(&key)
                .execute(&mut *tx)
                .await?;
            let Some(raw) = sqlx::query_scalar::<_, Vec<u8>>("SELECT value FROM docs WHERE key=?")
                .bind(&key)
                .fetch_optional(&mut *tx)
                .await?
            else {
                return Ok(Withdrawal::Absent);
            };
            let mut record = self.effects.unseal(&raw)?;
            let sender = record["run"]["requester_user_id"]
                .as_str()
                .or(record["message"]["author_id"].as_str());
            if !owner && sender != Some(actor) {
                return Ok(Withdrawal::Refused);
            }
            match record["status"].as_str().unwrap_or("") {
                "pending_review" | "reviewing" => {}
                "acceptable" => return Ok(Withdrawal::Admitted),
                other => return Ok(Withdrawal::Finished(other.to_owned())),
            }
            let sid = record["session_id"]
                .as_str()
                .ok_or_else(|| anyhow!("Missing review session"))?
                .to_owned();
            let pointer = format!("manager_pending:{sid}");
            crate::runtime::send_future(self.effects.review_refused_in(&mut tx, &sid, id, &record))
                .await?;
            record["status"] = json!("cancelled");
            record["generation"] = Value::Null;
            record["updated_at"] = json!(now());
            crate::runtime::send_future(self.effects.write_document_in(&mut tx, &key, &record))
                .await?;
            let meta = json!({"author_id":record["message"]["author_id"],"context_eligible":false,"queued":false});
            crate::runtime::send_future(self.effects.write_document_in(
                &mut tx,
                &format!("message_meta:{id}"),
                &meta,
            ))
            .await?;
            let pending: Option<Vec<u8>> = sqlx::query_scalar("SELECT value FROM docs WHERE key=?")
                .bind(&pointer)
                .fetch_optional(&mut *tx)
                .await?;
            if pending
                .as_ref()
                .map(|v| self.effects.unseal(v))
                .transpose()?
                .is_some_and(|v| v["id"] == id)
            {
                sqlx::query("DELETE FROM docs WHERE key=?")
                    .bind(&pointer)
                    .execute(&mut *tx)
                    .await?;
            }
            sqlx::query(
                "INSERT INTO events(session_id,kind,payload) VALUES(?,'manager_verdict',?)",
            )
            .bind(&sid)
            .bind(self.effects.encode_user_record(&self.public(&record))?)
            .execute(&mut *tx)
            .await?;
            tx.commit().await?;
            self.effects.reconcile_requester_slots().await?;
            Ok(Withdrawal::Withdrawn)
        }
    }
    pub fn claim_manager_review<'s>(
        &'s self,
        id: &'s str,
    ) -> impl std::future::Future<Output = Result<Option<Value>>> + Send + 's {
        async move {
            let key = format!("manager_review:{id}");
            let Some(saved) = self.effects.read_document(&key).await? else {
                return Ok(None);
            };
            if saved["status"] != "pending_review"
                || !self.effects.requester_claim_ready(&saved["run"]).await?
            {
                return Ok(None);
            }
            let mut tx = self.pool.begin().await?;
            sqlx::query("UPDATE docs SET value=value WHERE key=?")
                .bind(&key)
                .execute(&mut *tx)
                .await?;
            let Some(raw) = sqlx::query_scalar::<_, Vec<u8>>("SELECT value FROM docs WHERE key=?")
                .bind(&key)
                .fetch_optional(&mut *tx)
                .await?
            else {
                return Ok(None);
            };
            let mut record = self.effects.unseal(&raw)?;
            if record["status"] != "pending_review" {
                return Ok(None);
            }
            crate::runtime::send_future(
                self.effects.require_active_session_in(
                    &mut tx,
                    record["session_id"]
                        .as_str()
                        .ok_or_else(|| anyhow!("Missing review session"))?,
                ),
            )
            .await?;
            record["status"] = json!("reviewing");
            record["generation"] = json!(uuid::Uuid::new_v4().to_string());
            record["deadline"] = json!(now() + 50);
            crate::runtime::send_future(self.effects.write_document_in(&mut tx, &key, &record))
                .await?;
            tx.commit().await?;
            Ok(Some(record))
        }
    }
    pub fn finish_manager_review<'s>(
        &'s self,
        observed: &'s Value,
        state: &'s str,
        verdict: Option<Verdict>,
    ) -> impl std::future::Future<Output = Result<bool>> + Send + 's {
        async move {
            if !matches!(state, "acceptable" | "unacceptable" | "review_error") {
                return Err(anyhow!("Invalid manager state"));
            }
            let id = observed["id"]
                .as_str()
                .ok_or_else(|| anyhow!("Review ID missing"))?;
            let sid = observed["session_id"]
                .as_str()
                .ok_or_else(|| anyhow!("Review session missing"))?;
            let key = format!("manager_review:{id}");
            let pointer = format!("manager_pending:{sid}");
            let mut tx = self.pool.begin().await?;
            sqlx::query("UPDATE docs SET value=value WHERE key=?")
                .bind(&key)
                .execute(&mut *tx)
                .await?;
            let raw: Vec<u8> = sqlx::query_scalar("SELECT value FROM docs WHERE key=?")
                .bind(&key)
                .fetch_one(&mut *tx)
                .await?;
            let mut record = self.effects.unseal(&raw)?;
            if record["status"] != "reviewing" || record["generation"] != observed["generation"] {
                return Ok(false);
            }
            let pending: Option<Vec<u8>> = sqlx::query_scalar("SELECT value FROM docs WHERE key=?")
                .bind(&pointer)
                .fetch_optional(&mut *tx)
                .await?;
            if pending
                .as_ref()
                .map(|v| self.effects.unseal(v))
                .transpose()?
                .is_none_or(|v| v["id"] != id)
            {
                return Ok(false);
            }
            if (state == "unacceptable" && verdict != Some(Verdict::Unacceptable))
                || (state == "review_error" && verdict.is_some())
            {
                return Err(anyhow!("Review state and verdict disagree"));
            }
            let acceptable = state == "acceptable";
            if acceptable {
                // Without a verdict only the owner's saved choice passes it, marked as such.
                let passed_on = verdict.is_none()
                    && observed["not_reviewed"] == true
                    && record["settings"]["allow_unreviewed"] == true;
                if passed_on {
                    record["not_reviewed"] = json!(true);
                } else if verdict != Some(Verdict::Acceptable) {
                    return Err(anyhow!("Acceptable verdict required"));
                }
                if record["deadline"].as_u64().unwrap_or(0) <= now() {
                    return Err(anyhow!("Manager review lease expired"));
                }
                let mut run = crate::runtime::send_future(
                    self.effects.review_accepted_in(&mut tx, sid, id, &record),
                )
                .await?;
                run["run_revision"] = json!(1);
                crate::runtime::send_future(self.effects.admit_message_in(
                    &mut tx,
                    id,
                    sid,
                    &run,
                    &record["message"],
                    &format!("manager:{id}"),
                ))
                .await?;
            } else {
                crate::runtime::send_future(
                    self.effects.review_refused_in(&mut tx, sid, id, &record),
                )
                .await?;
            }
            record["status"] = json!(state);
            record["verdict"] = json!(verdict);
            record["error"] = if state == "review_error" {
                json!("Review could not be completed. This message was not sent to the agent; you may submit a new message.")
            } else {
                Value::Null
            };
            record["usage"] = observed["usage"].clone();
            // Why it failed, in fixed words; private like the rest of the record.
            record["failure"] = observed["failure"].clone();
            // Whether a model answered at all, which keeps a failed review counted.
            record["answered"] = observed["answered"].clone();
            // Which model of the job decided, and what the decision model said.
            record["by"] = observed["by"].clone();
            record["decision"] = observed["decision"].clone();
            record["updated_at"] = json!(now());
            // Retain submission and criteria as private audit evidence; public views expose only status.
            crate::runtime::send_future(self.effects.write_document_in(&mut tx, &key, &record))
                .await?;
            sqlx::query("DELETE FROM docs WHERE key=?")
                .bind(&pointer)
                .execute(&mut *tx)
                .await?;
            sqlx::query(
                "INSERT INTO events(session_id,kind,payload) VALUES(?,'manager_verdict',?)",
            )
            .bind(sid)
            .bind(self.effects.encode_user_record(&self.public(&record))?)
            .execute(&mut *tx)
            .await?;
            tx.commit().await?;
            crate::runtime::send_future(self.effects.review_recorded(&record)).await;
            if state == "review_error" {
                if let Err(error) = self.effects.review_uncounted(observed).await {
                    tracing::warn!("Failed review stays counted as a message: {error}");
                }
            }
            if state != "acceptable" {
                self.effects.reconcile_requester_slots().await?;
            }
            Ok(true)
        }
    }
}
