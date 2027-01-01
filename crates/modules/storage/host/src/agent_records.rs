//! Per-agent records in the agent plane: table setup and the agent's model choice.
use crate::StorageStore;
use anyhow::{anyhow, Result};
use serde_json::{json, Value};
use sqlx::Row;

impl StorageStore {
    /// Create agent-owned tables and migrate the legacy default agent and prompt slots once.
    pub async fn init_agent_tables(&self) -> Result<()> {
        sqlx::raw_sql("CREATE TABLE IF NOT EXISTS agent_memberships(user_id TEXT NOT NULL,agent_id TEXT NOT NULL,value BLOB NOT NULL,PRIMARY KEY(user_id,agent_id));
            CREATE TABLE IF NOT EXISTS agents(
            id TEXT PRIMARY KEY, name TEXT NOT NULL, description TEXT NOT NULL,
            provider TEXT NOT NULL, model TEXT NOT NULL, status TEXT NOT NULL,
            metadata BLOB NOT NULL, revision INTEGER NOT NULL,
            created_at INTEGER NOT NULL, updated_at INTEGER NOT NULL,
            avatar_color TEXT NOT NULL DEFAULT '',
            avatar_image TEXT NOT NULL DEFAULT '');
            CREATE TABLE IF NOT EXISTS agent_connections(
            id TEXT PRIMARY KEY, agent_id TEXT NOT NULL REFERENCES agents(id),
            connection_type TEXT NOT NULL, section TEXT NOT NULL,
            enabled INTEGER NOT NULL CHECK(enabled IN (0,1)), config BLOB NOT NULL,
            revision INTEGER NOT NULL, created_at INTEGER NOT NULL, updated_at INTEGER NOT NULL);
            CREATE INDEX IF NOT EXISTS agent_connections_agent ON agent_connections(agent_id,section);
            CREATE TABLE IF NOT EXISTS agent_prompts(
            id TEXT PRIMARY KEY, agent_id TEXT NOT NULL REFERENCES agents(id),
            slot_name TEXT NOT NULL, order_index INTEGER NOT NULL,
            lock INTEGER NOT NULL CHECK(lock IN (0,1)),
            merge_mode TEXT NOT NULL CHECK(merge_mode IN ('replace','append')),
            content BLOB NOT NULL, revision INTEGER NOT NULL, updated_at INTEGER NOT NULL,
            UNIQUE(agent_id,slot_name));
            CREATE INDEX IF NOT EXISTS agent_prompts_order ON agent_prompts(agent_id,order_index,slot_name);")
            .execute(&self.agent_pool).await?;
        for schema in [
            crate::prompt_versions::SCHEMA,
            crate::review_outcomes::SCHEMA,
            crate::review_usage::SCHEMA,
        ] {
            sqlx::raw_sql(schema).execute(&self.agent_pool).await?;
        }
        webagent_storage::revisions::install_agent(&self.agent_pool).await?;
        let mut tx = self.agent_pool.begin().await?;
        let exists: Option<String> =
            sqlx::query_scalar("SELECT id FROM agents WHERE id='shared_default'")
                .fetch_optional(&mut *tx)
                .await?;
        if exists.is_none() {
            let model_blob: Option<Vec<u8>> =
                sqlx::query_scalar("SELECT value FROM docs WHERE key='agent:shared_default:model'")
                    .fetch_optional(&mut *tx)
                    .await?;
            let old_model = model_blob
                .map(|blob| self.unseal(&blob))
                .transpose()?
                .unwrap_or(json!({"model":"gpt-6-luna"}));
            let ability_blob: Option<Vec<u8>> = sqlx::query_scalar(
                "SELECT value FROM docs WHERE key='agent_abilities:shared_default'",
            )
            .fetch_optional(&mut *tx)
            .await?;
            let old_abilities = ability_blob
                .map(|blob| self.unseal(&blob))
                .transpose()?
                .unwrap_or(json!({"revision":0,"visibility":{},"skill_visibility":{}}));
            let mut modes = serde_json::Map::new();
            if let Some(old) = old_abilities["visibility"].as_object() {
                for (id, mode) in old {
                    if mode != "off" {
                        modes.insert(id.clone(), mode.clone());
                    }
                }
            }
            let metadata = json!({"discovery_default":"on_request","ability_modes":modes,
                "skill_modes":old_abilities["skill_visibility"],"tool_modes":{},"ability_access":{},
                "ability_revision":old_abilities["revision"].as_i64().unwrap_or(0).max(0),
                // The onboarding agent: anyone may chat, signed-out visitors too.
                "member_access":{"visitor_access":true}});
            let now: i64 = sqlx::query_scalar("SELECT CAST(strftime('%s','now') AS INTEGER)")
                .fetch_one(&mut *tx)
                .await?;
            sqlx::query("INSERT INTO agents(id,name,description,provider,model,status,metadata,revision,created_at,updated_at) VALUES(?,?,?,?,?,?,?,?,?,?)")
                .bind("shared_default").bind(webagent_configuration::brand::name()).bind("")
                .bind(old_model["provider"].as_str().unwrap_or("openai_subscription"))
                .bind(old_model["model"].as_str().unwrap_or("gpt-6-luna"))
                .bind("active").bind(if self.agent_cipher.is_some(){self.seal_agent(&metadata)?}else{self.seal(&metadata)?})
                .bind(old_abilities["revision"].as_i64().unwrap_or(0).max(0))
                .bind(now).bind(now).execute(&mut *tx).await?;
            if let Some(old) = old_abilities["visibility"].as_object() {
                for (id, mode) in old {
                    sqlx::query("INSERT INTO agent_connections(id,agent_id,connection_type,section,enabled,config,revision,created_at,updated_at) VALUES(?,?,?,?,?,?,?,?,?)")
                        .bind(format!("ability:{id}")).bind("shared_default").bind(id).bind("ability")
                        .bind((mode != "off") as i64).bind(if self.agent_cipher.is_some(){self.seal_agent(&json!({}))?}else{self.seal(&json!({}))?})
                        .bind(1_i64).bind(now).bind(now).execute(&mut *tx).await?;
                }
            }
            sqlx::query("INSERT INTO agent_prompts(id,agent_id,slot_name,order_index,lock,merge_mode,content,revision,updated_at)
                SELECT 'shared_default:'||slot_name,'shared_default',slot_name,order_index,locked,merge_mode,content,revision,updated_at FROM prompt_slots")
                .execute(&mut *tx).await?;
        }
        tx.commit().await?;
        webagent_agents::avatar::install(&self.agent_pool).await?;
        crate::agent_plane::add_accounts_column(&self.agent_pool).await?;
        Ok(())
    }

    /// Read the bound agent model assignment from its canonical agent table.
    pub async fn agent_model(&self) -> Result<Value> {
        let row = sqlx::query("SELECT provider,model FROM agents WHERE id=?")
            .bind(&self.agent_id)
            .fetch_one(&self.agent_pool)
            .await?;
        Ok(json!({"provider":row.get::<String,_>("provider"),"model":row.get::<String,_>("model")}))
    }

    /// Replace the bound agent provider/model assignment and advance its table revision.
    pub async fn save_agent_model(&self, value: &Value) -> Result<()> {
        sqlx::query("UPDATE agents SET provider=?,model=?,revision=revision+1,updated_at=strftime('%s','now') WHERE id=?")
            .bind(value["provider"].as_str().ok_or_else(||anyhow!("Missing provider"))?)
            .bind(value["model"].as_str().ok_or_else(||anyhow!("Missing model"))?)
            .bind(&self.agent_id)
            .execute(&self.agent_pool).await?;
        Ok(())
    }
}
