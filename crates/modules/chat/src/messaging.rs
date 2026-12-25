//! Agent Management cross-session delivery: argument validation and deterministic identity helpers.
use crate::{digest, RecordCodec};
use anyhow::{anyhow, bail, Result};
use serde::Deserialize;
use serde_json::{json, Value};
use sqlx::{Sqlite, Transaction};

/// Key prefix of a background notice staged for a parent conversation
/// (`background_notice:<parent>:<event>`); its delivery receipt is `receipt:` + the rest.
pub const NOTICE_PREFIX: &str = "background_notice:";
/// The first key after every [`NOTICE_PREFIX`] key (`;` follows `:`).
pub const NOTICE_END: &str = "background_notice;";

pub fn starts(name: &str) -> bool {
    matches!(name, "start_session" | "start_spawn" | "delegate_to_agent")
}

pub fn owns(name: &str) -> bool {
    starts(name) || name == "message_session"
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MessageArgs {
    pub session_id: String,
    pub text: String,
    #[serde(default = "steer")]
    pub delivery: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StartArgs {
    pub text: String,
    pub agent_id: Option<String>,
    pub title: Option<String>,
    /// Send the starting session the new session's result when its runs end.
    #[serde(default)]
    pub notify: bool,
}

fn steer() -> String {
    "steer".into()
}

/// The author line of a delivered agent message `b` (its binding). When the receiving agent's
/// reach does not admit the sending agent's owner (`source_private`, PERSONAL-REACH), the
/// sending agent and its conversation stay unnamed.
pub fn author_name(b: &Value) -> String {
    if b["source_private"] == true {
        return "Message from another of the user's agents".into();
    }
    format!(
        "Message from {} · {}",
        b["source_agent_id"].as_str().unwrap_or("agent"),
        b["source_title"].as_str().unwrap_or("conversation")
    )
}

/// The binding `b` as the receiving chat shows it: with `source_private` set, the sending
/// chat's title and id, the sending agent and the account are left out. The stored record
/// keeps them for the checks at delivery.
pub fn public_binding(b: &Value) -> Value {
    let mut shown = b.clone();
    if b["source_private"] == true {
        if let Some(map) = shown.as_object_mut() {
            for field in [
                "source_title",
                "source_session_id",
                "source_agent_id",
                "owner_user_id",
            ] {
                map.remove(field);
            }
        }
    }
    shown
}

pub fn checked_text(text: &str) -> Result<()> {
    if text.trim().is_empty()
        || text.len() > 65536
        || text
            .chars()
            .any(|c| c.is_control() && !matches!(c, '\n' | '\r' | '\t'))
    {
        bail!("Invalid message text");
    }
    Ok(())
}

pub fn stable_id(domain: &str, value: &Value) -> String {
    let hash = digest(&json!([domain, value]));
    let mut bytes = [0u8; 16];
    for (i, b) in bytes.iter_mut().enumerate() {
        *b = u8::from_str_radix(&hash[i * 2..i * 2 + 2], 16).unwrap();
    }
    bytes[6] = (bytes[6] & 15) | 80;
    bytes[8] = (bytes[8] & 63) | 128;
    uuid::Uuid::from_bytes(bytes).to_string()
}

#[derive(Debug)]
pub struct AuthorityChanged(pub &'static str);
impl std::fmt::Display for AuthorityChanged {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.0)
    }
}
impl std::error::Error for AuthorityChanged {}

pub fn authority_changed(reason: &'static str) -> anyhow::Error {
    AuthorityChanged(reason).into()
}

/// Capacity is checked under the same SQLite writer as child creation, including competing loop processes.
pub async fn require_spawn_capacity<C: RecordCodec>(
    codec: &C,
    tx: &mut Transaction<'_, Sqlite>,
    source: &str,
    limits: &Value,
) -> Result<()> {
    if limits.is_null() {
        return Ok(());
    }
    let depth = limits["depth"]
        .as_u64()
        .ok_or_else(|| anyhow!("Helper depth missing"))?;
    let max_depth = limits["max_depth"]
        .as_u64()
        .filter(|v| *v <= 5)
        .ok_or_else(|| anyhow!("Invalid helper depth limit"))?;
    let max_children = limits["max_children"]
        .as_u64()
        .filter(|v| *v <= 10)
        .ok_or_else(|| anyhow!("Invalid helper breadth limit"))?;
    let max_active = limits["max_active"]
        .as_u64()
        .filter(|v| (1..=20).contains(v))
        .ok_or_else(|| anyhow!("Invalid helper capacity"))?;
    if depth > max_depth {
        bail!("Helper recursion depth reached");
    }
    let prefix = format!("receipt:agent_message:{source}:");
    let rows = sqlx::query_scalar::<_, Vec<u8>>(
        "SELECT value FROM docs WHERE substr(key,1,length(?))=? LIMIT 1001",
    )
    .bind(&prefix)
    .bind(&prefix)
    .fetch_all(&mut **tx)
    .await?;
    if rows.len() > 1000 {
        bail!("Parent helper history quota reached");
    }
    let mut total = 0u64;
    let mut active = 0u64;
    for raw in rows {
        let receipt = codec.unseal(&raw)?;
        if receipt["result"]["session_created"] != true {
            continue;
        }
        total += 1;
        let id = receipt["result"]["session_id"]
            .as_str()
            .ok_or_else(|| anyhow!("Child identity missing"))?;
        let runs: i64 = sqlx::query_scalar("SELECT count(*) FROM run_index WHERE session_id=? AND status NOT IN ('completed','cancelled','failed','stopped')")
            .bind(id)
            .fetch_one(&mut **tx)
            .await?;
        let q = crate::followup::queue_read_tx(codec, tx, id).await?;
        if runs > 0
            || q["entries"]
                .as_array()
                .into_iter()
                .flatten()
                .any(|v| matches!(v["status"].as_str(), Some("pending" | "reviewing" | "held")))
        {
            active += 1;
        }
    }
    if active >= max_active || depth > 0 && total >= max_children {
        bail!("Helper capacity reached");
    }
    Ok(())
}

#[cfg(test)]
mod private_source_tests {
    use super::*;

    #[test]
    fn a_message_from_out_of_reach_names_no_agent_or_chat() {
        let b = json!({"source_agent_id":"shared_default","source_title":"Divorce settlement numbers",
            "source_session_id":"s1","owner_user_id":"alice","text":"Find flights","source_private":true});
        assert_eq!(author_name(&b), "Message from another of the user's agents");
        let shown = public_binding(&b);
        for field in [
            "source_title",
            "source_session_id",
            "source_agent_id",
            "owner_user_id",
        ] {
            assert!(shown.get(field).is_none(), "{field}: {shown}");
        }
        assert_eq!(shown["text"], "Find flights");
        let open =
            json!({"source_agent_id":"travel","source_title":"Trip","source_session_id":"s1"});
        assert_eq!(author_name(&open), "Message from travel · Trip");
        assert_eq!(public_binding(&open), open);
    }
}
