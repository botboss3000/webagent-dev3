//! Optional package data belongs to the authenticated user, always AEAD sealed.
use super::*;
use crate::session::{ChatSessionStoreExt, MainNotesStoreExt};
#[allow(async_fn_in_trait)]
pub trait ModuleRecordsStoreExt {
    /// Only failed work with no consequential calls can retry as a new occurrence attempt.
    /// Read trusted private interactions from this user/run, never inherited history.
    async fn module_retry_safe(&self, run: &Value) -> Result<bool>;
    /// Whether this user has a module event after `after` (what `module_events` would return).
    async fn module_events_after(&self, after: i64) -> Result<bool>;
    async fn module_events(&self, after: i64) -> Result<Value>;
}
impl ModuleRecordsStoreExt for Store {
    /// Only failed work with no consequential calls can retry as a new occurrence attempt.
    /// Read trusted private interactions from this user/run, never inherited history.
    async fn module_retry_safe(&self, run: &Value) -> Result<bool> {
        if run["status"] != "failed" || run["uncertain"] == true {
            return Ok(false);
        }
        if let Some(name) = run["pending"]["name"].as_str() {
            if !webagent_native_catalog::is_read(name) {
                return Ok(false);
            }
        }
        let Some(rid) = run["id"].as_str() else {
            return Ok(false);
        };
        let Some(sid) = run["session_id"].as_str() else {
            return Ok(false);
        };
        let count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM interactions WHERE run_id=?")
            .bind(rid)
            .fetch_one(&self.pool)
            .await?;
        let largest: Option<i64> =
            sqlx::query_scalar("SELECT MAX(length(item)) FROM interactions WHERE run_id=?")
                .bind(rid)
                .fetch_one(&self.pool)
                .await?;
        if count > 512 || largest.is_some_and(|bytes| bytes > 65536) {
            return Ok(false);
        }
        let rows = sqlx::query(
            "SELECT session_id,item FROM interactions WHERE run_id=? ORDER BY seq LIMIT 512",
        )
        .bind(rid)
        .fetch_all(&self.pool)
        .await?;
        let mut calls = std::collections::HashSet::new();
        let mut outputs = std::collections::HashSet::new();
        for row in rows {
            if row.get::<String, _>("session_id") != sid {
                return Ok(false);
            }
            let item = self.unseal(&row.get::<Vec<u8>, _>("item"))?;
            // Stored items may be compressed; the evidence bound applies to the decoded item.
            if serde_json::to_vec(&item)?.len() > 65536 {
                return Ok(false);
            }
            if matches!(
                item["type"].as_str(),
                Some("function_call" | "function_call_output")
            ) {
                let Some(call_id) = item["call_id"].as_str().filter(|id| {
                    !id.is_empty() && id.len() <= 256 && !id.chars().any(char::is_control)
                }) else {
                    return Ok(false);
                };
                if item["type"] == "function_call" {
                    if !item["name"]
                        .as_str()
                        .is_some_and(webagent_native_catalog::is_read)
                        || !calls.insert(call_id.to_owned())
                    {
                        return Ok(false);
                    }
                } else if !calls.contains(call_id) || !outputs.insert(call_id.to_owned()) {
                    return Ok(false);
                }
            }
        }
        // An interrupted authorized read needs no result to establish absence of
        // consequential effects; orphaned or duplicate results are ambiguous.
        Ok(true)
    }

    /// Whether this user has a module event after `after` (what `module_events` would return).
    async fn module_events_after(&self, after: i64) -> Result<bool> {
        Ok(sqlx::query_scalar::<_, i64>(
            "SELECT EXISTS(SELECT 1 FROM notification_outbox WHERE source_user=? AND seq>?)",
        )
        .bind(&self.user_id)
        .bind(after)
        .fetch_one(&self.app_pool)
        .await?
            != 0)
    }
    async fn module_events(&self, after: i64) -> Result<Value> {
        let bounds = self.notification_page(after, 1).await?;
        if bounds["error"] == "cursor_expired" {
            return Ok(
                json!({"events":[],"error":"cursor_expired","pruned_through":bounds["pruned_through"],"latest_seq":bounds["latest_seq"],"next_seq":bounds["latest_seq"]}),
            );
        }
        let rows=sqlx::query("SELECT seq,event_id,type,session_id,run_id,agent_id,payload,created_at FROM notification_outbox WHERE source_user=? AND seq>? ORDER BY seq LIMIT 128")
            .bind(&self.user_id).bind(after).fetch_all(&self.app_pool).await?;
        let mut events = Vec::new();
        for row in rows {
            let payload: Value = serde_json::from_str(&row.get::<String, _>("payload"))?;
            let rid = row.get::<Option<String>, _>("run_id");
            let mut chain = Vec::new();
            let mut settled = json!({});
            if let Some(rid) = &rid {
                // LONG-RUN S1: looked at only, so the shared kept copy.
                if let Some(run) = self.run_fields(&format!("run:{rid}")).await? {
                    settled = json!({"outcome":run["status"],"is_incomplete":run["status"]!="completed","is_voluntary_stop":run["status"]=="cancelled"||run["error"]=="Cancelled by user"});
                    if let Some(automation) = run["module_binding"]["automation_id"].as_str() {
                        chain.extend(
                            run["module_binding"]["causal_chain"]
                                .as_array()
                                .into_iter()
                                .flatten()
                                .filter_map(|v| v.as_str().map(str::to_owned)),
                        );
                        if !chain.iter().any(|id| id == automation) {
                            chain.push(automation.to_owned());
                        }
                    }
                }
            }
            let mut payload = payload;
            if row.get::<String, _>("type") == "main_notes.updated" {
                let agent = row.get::<String, _>("agent_id");
                let there = agent == "shared_default"
                    || sqlx::query_scalar(
                        "SELECT EXISTS(SELECT 1 FROM agent_directory WHERE id=?)",
                    )
                    .bind(&agent)
                    .fetch_one(&self.app_pool)
                    .await?;
                if !there || self.agent_stop(&agent).await?.is_some() {
                    // Stopped: its automations are refused meanwhile, so nobody misses the change.
                    // Deleted since (an event may be read days later): its notes are gone. Either
                    // way the person's other events go on.
                    payload = Value::Null;
                } else if let Some(version) = payload["status"].as_str() {
                    payload = self.for_agent(&agent).await?.main_chat_state().await?["changes"]
                        [version]
                        .clone();
                }
            }
            let webhook_id = if row.get::<String, _>("type") == "webhook.received" {
                payload["status"].clone()
            } else {
                Value::Null
            };
            events.push(json!({"webhook_id":webhook_id,"id":row.get::<String,_>("event_id"),"kind":row.get::<String,_>("type"),"causal_chain":chain,"outcome":settled["outcome"],"is_incomplete":settled["is_incomplete"],"is_voluntary_stop":settled["is_voluntary_stop"],"seq":row.get::<i64,_>("seq"),"event_id":row.get::<String,_>("event_id"),"type":row.get::<String,_>("type"),"session_id":row.get::<String,_>("session_id"),"run_id":row.get::<Option<String>,_>("run_id"),"agent_id":row.get::<String,_>("agent_id"),"payload":payload,"created_at":row.get::<i64,_>("created_at")}));
        }
        let next = events
            .last()
            .and_then(|v| v["seq"].as_i64())
            .unwrap_or(after);
        if !events.is_empty() {
            // No automation or watch follows a hidden chat; its id is not told anywhere.
            let hidden: std::collections::HashSet<String> = self
                .session_facts()
                .await
                .ok_or_else(|| anyhow!("Session facts unavailable"))?
                .into_iter()
                .filter(|fact| fact.has(webagent_storage::revisions::FLAG_HIDDEN))
                .map(|fact| fact.id)
                .collect();
            events.retain(|event| {
                event["session_id"]
                    .as_str()
                    .is_none_or(|sid| !hidden.contains(sid))
            });
        }
        Ok(json!({"events":events,"next_seq":next}))
    }
}
