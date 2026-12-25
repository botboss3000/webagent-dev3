//! Private title/chat-visible text search. No plaintext index or runtime input scan.
use anyhow::Result;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sqlx::Row;
use webagent_storage_host::StorageStore;
const ROWS: usize = 128;
pub const RECORD_BYTES: usize = 2 * 1024 * 1024;
pub const PAGE_BYTES: usize = 8 * 1024 * 1024;

#[derive(Debug)]
pub struct InvalidSearch;
impl std::fmt::Display for InvalidSearch {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Invalid or expired search parameters/continuation")
    }
}
impl std::error::Error for InvalidSearch {}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
/// A sealed search continuation (opaque to callers).
pub struct Cursor {
    version: u8,
    user: String,
    query: String,
    status: String,
    /// Public so root tests can expire a continuation.
    pub expires: u64,
    last_key: String,
    upper_key: String,
    titles_done: bool,
    seq: i64,
    upper_seq: i64,
    skipped: usize,
    #[serde(default)]
    agent: Option<String>,
}
fn invalid() -> anyhow::Error {
    InvalidSearch.into()
}
// Offsets refer to original Unicode characters, not byte offsets in lowercase text.
pub fn snippet(text: &str, query: &str) -> Option<String> {
    let offset = text.to_lowercase().find(query)?;
    let mut bytes = 0;
    let mut position: usize = 0;
    for ch in text.chars() {
        if bytes >= offset {
            break;
        }
        bytes += ch.to_lowercase().collect::<String>().len();
        position += 1;
    }
    let start = position.saturating_sub(60);
    Some(
        text.chars()
            .skip(start)
            .take(240)
            .map(|c| if c.is_control() { ' ' } else { c })
            .collect(),
    )
}

/// Private session title and chat-text search. Methods on the storage handle; import the trait to call them on `Store`.
pub trait SessionSearch {
    fn search_private_sessions<'a>(
        &'a self,
        query: &'a str,
        status: &'a str,
        limit: usize,
        continuation: Option<&'a str>,
    ) -> impl std::future::Future<Output = Result<Value>> + Send + 'a;
    fn search_private_sessions_scoped<'a>(
        &'a self,
        query: &'a str,
        status: &'a str,
        limit: usize,
        continuation: Option<&'a str>,
        agent: Option<&'a str>,
    ) -> impl std::future::Future<Output = Result<Value>> + Send + 'a;
}

impl SessionSearch for StorageStore {
    fn search_private_sessions<'a>(
        &'a self,
        query: &'a str,
        status: &'a str,
        limit: usize,
        continuation: Option<&'a str>,
    ) -> impl std::future::Future<Output = Result<Value>> + Send + 'a {
        webagent_boundary::future(async move {
            self.search_private_sessions_scoped(query, status, limit, continuation, None)
                .await
        })
    }
    fn search_private_sessions_scoped<'a>(
        &'a self,
        query: &'a str,
        status: &'a str,
        limit: usize,
        continuation: Option<&'a str>,
        agent: Option<&'a str>,
    ) -> impl std::future::Future<Output = Result<Value>> + Send + 'a {
        webagent_boundary::future(async move {
            let query = query.trim().to_lowercase();
            if query.is_empty()
                || query.len() > 256
                || query.chars().count() > 128
                || query.chars().any(char::is_control)
                || !matches!(status, "active" | "archived")
                || !(1..=50).contains(&limit)
            {
                return Err(invalid());
            }
            let mut tx = self.pool.begin().await?;
            let mut cursor = if let Some(token) = continuation {
                if token.len() > 4096
                    || token.len() % 2 != 0
                    || !token.bytes().all(|b| b.is_ascii_hexdigit())
                {
                    return Err(invalid());
                }
                let bytes: Vec<u8> = (0..token.len())
                    .step_by(2)
                    .map(|i| u8::from_str_radix(&token[i..i + 2], 16).map_err(|_| invalid()))
                    .collect::<Result<_>>()?;
                let c: Cursor = serde_json::from_value(self.unseal(&bytes).map_err(|_| invalid())?)
                    .map_err(|_| invalid())?;
                if c.version != 1
                    || c.user != self.current_user_id()
                    || c.query != query
                    || c.status != status
                    || c.agent.as_deref() != agent
                    || c.expires <= webagent_host_core::now()
                    || c.seq < 0
                    || c.seq > c.upper_seq
                {
                    return Err(invalid());
                }
                c
            } else {
                Cursor {
                    version: 1,
                    user: self.current_user_id().to_owned(),
                    query: query.clone(),
                    status: status.to_owned(),
                    expires: webagent_host_core::now() + 900,
                    last_key: "session:".into(),
                    upper_key: sqlx::query_scalar(
                        "SELECT COALESCE(MAX(key),'session:') FROM docs WHERE key GLOB 'session:*'",
                    )
                    .fetch_one(&mut *tx)
                    .await?,
                    titles_done: false,
                    seq: 0,
                    upper_seq: sqlx::query_scalar("SELECT COALESCE(MAX(seq),0) FROM chat")
                        .fetch_one(&mut *tx)
                        .await?,
                    skipped: 0,
                    agent: agent.map(str::to_owned),
                }
            };
            let mut results = Vec::new();
            let mut scanned = 0;
            let mut bytes = 0;
            let initial_skipped = cursor.skipped;
            while scanned < ROWS && results.len() < limit {
                if !cursor.titles_done {
                    // CASE avoids fetching oversized encrypted checkpoints into memory.
                    let row = sqlx::query("SELECT key,length(value) AS size,CASE WHEN length(value)<=? THEN value ELSE NULL END AS value FROM docs WHERE key GLOB 'session:*' AND key>? AND key<=? ORDER BY key LIMIT 1")
                    .bind(RECORD_BYTES as i64).bind(&cursor.last_key).bind(&cursor.upper_key).fetch_optional(&mut *tx).await?;
                    let Some(row) = row else {
                        cursor.titles_done = true;
                        continue;
                    };
                    let size = row.get::<i64, _>("size") as usize;
                    if size <= RECORD_BYTES && bytes + size > PAGE_BYTES {
                        break;
                    }
                    cursor.last_key = row.get("key");
                    scanned += 1;
                    if size > RECORD_BYTES {
                        cursor.skipped += 1;
                        continue;
                    }
                    bytes += size;
                    let doc = self.unseal(&row.get::<Vec<u8>, _>("value"))?;
                    if doc["module_silent"] == true
                        || doc["designer_hidden"] == true
                        || doc["status"] != status
                        || agent.is_some_and(|id| {
                            doc["agent_id"].as_str().unwrap_or("shared_default") != id
                        })
                    {
                        continue;
                    }
                    if let Some(text) = snippet(doc["title"].as_str().unwrap_or(""), &query) {
                        results.push(json!({"kind":"title","session_id":cursor.last_key.trim_start_matches("session:"),"agent_id":doc["agent_id"].as_str().unwrap_or("shared_default"),"title":doc["title"],"snippet":text}));
                    }
                } else {
                    let row = sqlx::query("SELECT c.seq,c.session_id,c.role,length(c.content) AS size,length(d.value) AS doc_size,CASE WHEN length(c.content)<=? THEN c.content ELSE NULL END AS content,CASE WHEN length(d.value)<=? THEN d.value ELSE NULL END AS value FROM chat c JOIN docs d ON d.key='session:'||c.session_id WHERE c.seq>? AND c.seq<=? AND c.role IN ('user','assistant') ORDER BY c.seq LIMIT 1")
                    .bind(RECORD_BYTES as i64).bind(RECORD_BYTES as i64).bind(cursor.seq).bind(cursor.upper_seq).fetch_optional(&mut *tx).await?;
                    let Some(row) = row else {
                        cursor.seq = cursor.upper_seq;
                        break;
                    };
                    let size = row.get::<i64, _>("size") as usize;
                    let doc_size = row.get::<i64, _>("doc_size") as usize;
                    if size <= RECORD_BYTES
                        && doc_size <= RECORD_BYTES
                        && bytes + size + doc_size > PAGE_BYTES
                    {
                        break;
                    }
                    cursor.seq = row.get("seq");
                    scanned += 1;
                    if size > RECORD_BYTES || doc_size > RECORD_BYTES {
                        cursor.skipped += 1;
                        continue;
                    }
                    bytes += size + doc_size;
                    let doc = self.unseal(&row.get::<Vec<u8>, _>("value"))?;
                    if doc["module_silent"] == true
                        || doc["designer_hidden"] == true
                        || doc["status"] != status
                        || agent.is_some_and(|id| {
                            doc["agent_id"].as_str().unwrap_or("shared_default") != id
                        })
                    {
                        continue;
                    }
                    let content = self.unseal(&row.get::<Vec<u8>, _>("content"))?;
                    if let Some(text) = content.as_str().and_then(|s| snippet(s, &query)) {
                        results.push(json!({"kind":"message","session_id":row.get::<String,_>("session_id"),"agent_id":doc["agent_id"].as_str().unwrap_or("shared_default"),"title":doc["title"],"seq":cursor.seq,"role":row.get::<String,_>("role"),"snippet":text}));
                    }
                }
            }
            tx.commit().await?;
            let complete = cursor.titles_done && cursor.seq >= cursor.upper_seq;
            let next = if complete {
                None
            } else {
                Some(
                    self.seal(&serde_json::to_value(&cursor)?)?
                        .iter()
                        .map(|b| format!("{b:02x}"))
                        .collect::<String>(),
                )
            };
            Ok(
                json!({"results":results,"continuation":next,"scan_complete":complete,"scanned_records":scanned,"scanned_bytes":bytes,"skipped_oversized":cursor.skipped-initial_skipped,"skipped_oversized_total":cursor.skipped,"incomplete_due_to_size":cursor.skipped>0,"bounds":{"records":ROWS,"record_bytes":RECORD_BYTES,"page_bytes":PAGE_BYTES},"order":"titles_by_session_id_then_messages_by_sequence","consistency":"initial_upper_bounds_current_content"}),
            )
        })
    }
}
