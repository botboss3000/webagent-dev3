//! Host-owned encrypted evidence uses the existing interaction identity and transaction.
use crate::StorageStore;
use anyhow::Result;
use serde_json::Value;
use sqlx::Row;
impl StorageStore {
    pub async fn attach_execution_metadata(
        &self,
        tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
        sid: &str,
        rid: &str,
        call_id: &str,
        value: &Value,
    ) -> Result<()> {
        let metadata: webagent_context_contracts::execution::Metadata =
            serde_json::from_value(value.clone())?;
        metadata.validate()?;
        let row=sqlx::query("SELECT execution_metadata FROM interactions WHERE session_id=? AND run_id=? AND step=?")
   .bind(sid).bind(rid).bind(format!("tool:{call_id}")).fetch_one(&mut **tx).await?;
        if let Some(bytes) = row.get::<Option<Vec<u8>>, _>("execution_metadata") {
            if self.unseal(&bytes)? != *value {
                anyhow::bail!("Execution metadata identity conflict");
            }
            return Ok(());
        }
        sqlx::query("UPDATE interactions SET execution_metadata=? WHERE session_id=? AND run_id=? AND step=? AND execution_metadata IS NULL")
   .bind(self.encode_user_record(value)?).bind(sid).bind(rid).bind(format!("tool:{call_id}")).execute(&mut **tx).await?;
        Ok(())
    }
}
