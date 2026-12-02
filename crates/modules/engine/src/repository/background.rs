//! Engine-owned encrypted background task CAS and transactional result delivery.
use crate::{
    ports::{AdmissionEffects, ChatEffects, NotificationEffects, Records, UsageEffects},
    repository::Repository,
};
use anyhow::{anyhow, Result};
use serde_json::{json, Value};

/// Finished background task records (cancelled, failed, or completed and delivered) kept per
/// account; older ones are deleted when a new task is created (C6).
pub const FINISHED_KEPT: i64 = 100;

impl<
        'a,
        R: Records,
        H: ChatEffects,
        Q: AdmissionEffects,
        N: NotificationEffects,
        U: UsageEffects,
    > Repository<'a, R, H, Q, N, U>
{
    pub async fn background_index(&self) -> Result<()> {
        sqlx::query("CREATE TABLE IF NOT EXISTS background_task_index(id TEXT PRIMARY KEY,session_id TEXT NOT NULL,revision INTEGER NOT NULL,status TEXT NOT NULL)").execute(self.pool).await?;
        sqlx::query("CREATE TABLE IF NOT EXISTS background_task_delivery(id TEXT PRIMARY KEY,run_id TEXT NOT NULL)").execute(self.pool).await?;
        Ok(())
    }
    /// Record that a task's result was delivered outside a run (as a background notice).
    pub async fn background_delivered(&self, task: &Value, owner: &str) -> Result<()> {
        let id = task["id"]
            .as_str()
            .ok_or_else(|| anyhow!("Invalid delivery identity"))?;
        self.background_index().await?;
        sqlx::query("INSERT OR IGNORE INTO background_task_delivery(id,run_id) VALUES(?,?)")
            .bind(id)
            .bind(owner)
            .execute(self.pool)
            .await?;
        Ok(())
    }
    /// Reads the task document only, so it needs no index table.
    pub async fn background_get(&self, id: &str) -> Result<Option<Value>> {
        let raw: Option<Vec<u8>> = sqlx::query_scalar("SELECT value FROM docs WHERE key=?")
            .bind(format!("background_task:{id}"))
            .fetch_optional(self.pool)
            .await?;
        raw.map(|raw| self.records.unseal(&raw)).transpose()
    }
    /// The index tables are created when the account database opens; a database opened
    /// another way gets them on the first failed read, then is read again.
    pub async fn background_scan(&self, sid: Option<&str>) -> Result<Vec<Value>> {
        let select = || {
            sqlx::query_scalar("SELECT id FROM background_task_index WHERE (? IS NULL OR session_id=?) AND (status IN ('queued','running') OR (status='completed' AND NOT EXISTS (SELECT 1 FROM background_task_delivery d WHERE d.id=background_task_index.id))) ORDER BY CASE WHEN status IN ('queued','running') THEN 0 ELSE 1 END,rowid LIMIT 256")
            .bind(sid).bind(sid)
        };
        let ids: Vec<String> = match select().fetch_all(self.pool).await {
            Ok(ids) => ids,
            Err(_) => {
                self.background_index().await?;
                select().fetch_all(self.pool).await?
            }
        };
        let mut tasks = Vec::new();
        for id in ids {
            if let Some(task) = self.background_get(&id).await? {
                tasks.push(task);
            }
        }
        Ok(tasks)
    }
    pub async fn background_claim_delivery(
        &self,
        tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
        run: &Value,
    ) -> Result<()> {
        let Some(ids) = run["background_delivered"].as_array() else {
            return Ok(());
        };
        let rid = run["id"]
            .as_str()
            .ok_or_else(|| anyhow!("Missing delivery run"))?;
        for id in ids {
            let id = id
                .as_str()
                .ok_or_else(|| anyhow!("Invalid delivery identity"))?;
            let raw: Vec<u8> = sqlx::query_scalar("SELECT value FROM docs WHERE key=?")
                .bind(format!("background_task:{id}"))
                .fetch_one(&mut **tx)
                .await?;
            let mut task = self.records.unseal(&raw)?;
            if task["user_id"] != self.records.current_user_id()
                || task["session_id"] != run["session_id"]
                || task["status"] != "completed"
            {
                return Err(anyhow!("Background delivery scope mismatch"));
            }
            if let Some(owner) = task["delivery_run_id"].as_str() {
                if owner != rid {
                    return Err(anyhow!("Background result already delivered"));
                }
            }
            sqlx::query("INSERT OR IGNORE INTO background_task_delivery(id,run_id) VALUES(?,?)")
                .bind(id)
                .bind(rid)
                .execute(&mut **tx)
                .await?;
            let owner: String =
                sqlx::query_scalar("SELECT run_id FROM background_task_delivery WHERE id=?")
                    .bind(id)
                    .fetch_one(&mut **tx)
                    .await?;
            if owner != rid {
                return Err(anyhow!("Background result already delivered"));
            }
            if task["delivery_run_id"] != rid {
                task["delivery_run_id"] = json!(rid);
                let revision = task["revision"].as_u64().unwrap_or(0) + 1;
                task["revision"] = json!(revision);
                sqlx::query("UPDATE background_task_index SET revision=? WHERE id=?")
                    .bind(revision as i64)
                    .bind(id)
                    .execute(&mut **tx)
                    .await?;
                sqlx::query("UPDATE docs SET value=? WHERE key=?")
                    .bind(self.records.seal(&task)?)
                    .bind(format!("background_task:{id}"))
                    .execute(&mut **tx)
                    .await?;
            }
        }
        Ok(())
    }
    pub fn background_cas<'s>(
        &'s self,
        task: &'s Value,
        expected: Option<u64>,
    ) -> impl std::future::Future<Output = Result<bool>> + Send + 's {
        async move {
            self.background_index().await?;
            let id = task["id"]
                .as_str()
                .ok_or_else(|| anyhow!("Missing task ID"))?;
            if task["user_id"] != self.records.current_user_id() {
                return Err(anyhow!("Task owner mismatch"));
            }
            let mut tx = self.pool.begin().await?;
            let _held = crate::runtime::held_write::start("background_cas");
            if !matches!(task["status"].as_str(), Some("cancelled" | "failed")) {
                crate::send_future(
                    self.chat.require_active_session(
                        &mut tx,
                        task["session_id"]
                            .as_str()
                            .ok_or_else(|| anyhow!("Missing task session"))?,
                    ),
                )
                .await?;
            }
            let changed = if let Some(revision) = expected {
                sqlx::query("UPDATE background_task_index SET revision=revision+1,status=? WHERE id=? AND revision=?")
                .bind(task["status"].as_str().unwrap_or("cancelled")).bind(id).bind(revision as i64)
                .execute(&mut *tx).await?.rows_affected()
            } else {
                sqlx::query("INSERT OR IGNORE INTO background_task_index(id,session_id,revision,status) SELECT ?,?,0,? WHERE (SELECT COUNT(*) FROM background_task_index b WHERE b.status IN ('queued','running') OR (b.status='completed' AND NOT EXISTS (SELECT 1 FROM background_task_delivery d WHERE d.id=b.id)))<256")
                .bind(id).bind(task["session_id"].as_str().unwrap_or("")).bind(task["status"].as_str().unwrap_or("queued"))
                .execute(&mut *tx).await?.rows_affected()
            };
            if changed == 0 {
                return Ok(false);
            }
            let mut saved = task.clone();
            saved["revision"] = json!(expected.map_or(0, |value| value + 1));
            sqlx::query("INSERT INTO docs(key,value) VALUES(?,?) ON CONFLICT(key) DO UPDATE SET value=excluded.value")
            .bind(format!("background_task:{id}")).bind(self.records.seal(&saved)?).execute(&mut *tx).await?;
            if expected.is_none() {
                prune_finished(&mut tx).await?;
            }
            tx.commit().await?;
            Ok(true)
        }
    }
}

/// Deletes the records, index rows and delivery marks of finished tasks past the newest
/// [`FINISHED_KEPT`] (by creation order). Queued, running and undelivered tasks are never
/// touched, so no result is lost; a later read of a pruned task finds nothing.
async fn prune_finished(tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>) -> Result<()> {
    const OLD: &str = "SELECT b.id FROM background_task_index b WHERE b.status IN ('cancelled','failed') OR (b.status='completed' AND EXISTS (SELECT 1 FROM background_task_delivery d WHERE d.id=b.id)) ORDER BY b.rowid DESC LIMIT -1 OFFSET ?";
    let old: Vec<String> = sqlx::query_scalar(OLD)
        .bind(FINISHED_KEPT)
        .fetch_all(&mut **tx)
        .await?;
    for id in old {
        sqlx::query("DELETE FROM docs WHERE key=?")
            .bind(format!("background_task:{id}"))
            .execute(&mut **tx)
            .await?;
        sqlx::query("DELETE FROM background_task_delivery WHERE id=?")
            .bind(&id)
            .execute(&mut **tx)
            .await?;
        sqlx::query("DELETE FROM background_task_index WHERE id=?")
            .bind(&id)
            .execute(&mut **tx)
            .await?;
    }
    Ok(())
}
