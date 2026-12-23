//! Run-notice cards a chat reader still holds that the server has deleted. A notice row
//! (`notice:<run id>`) is deleted without any message announcing it: by the engine when its
//! run resumes or settles, and by the loop-stall sweep when a loop serves again. A reader that
//! names the cards it holds is told which of them are gone, so it can drop them at once.
use anyhow::Result;
use serde_json::json;
use webagent_storage_host::StorageStore;

/// Notice ids one read may ask about; the page sends its newest ones.
pub const HELD_NOTICES_MAX: usize = 50;
/// Longest notice id accepted (`notice:` plus a run id).
const HELD_NOTICE_BYTES: usize = 80;

/// The held notice ids worth asking about: comma-separated `notice:` ids of at most 80 bytes,
/// first occurrence kept, at most [`HELD_NOTICES_MAX`]. Anything else in the list is ignored.
pub fn held_notice_ids(list: &str) -> Vec<String> {
    let mut ids: Vec<String> = Vec::new();
    for id in list.split(',') {
        if ids.len() == HELD_NOTICES_MAX {
            break;
        }
        if id.starts_with("notice:")
            && id.len() <= HELD_NOTICE_BYTES
            && !ids.iter().any(|held| held == id)
        {
            ids.push(id.to_owned());
        }
    }
    ids
}

/// Held run-notice lookups. Methods on the storage handle; import the trait to call them on `Store`.
pub trait HeldNotices {
    /// The ids among `ids` that are not a notice row of chat `sid`, in the order given. Reads
    /// ids only, never row content.
    fn chat_missing_notices<'a>(
        &'a self,
        sid: &'a str,
        ids: &'a [String],
    ) -> impl std::future::Future<Output = Result<Vec<String>>> + Send + 'a;
}

impl HeldNotices for StorageStore {
    fn chat_missing_notices<'a>(
        &'a self,
        sid: &'a str,
        ids: &'a [String],
    ) -> impl std::future::Future<Output = Result<Vec<String>>> + Send + 'a {
        webagent_boundary::future(async move {
            if ids.is_empty() {
                return Ok(Vec::new());
            }
            // One bound JSON list, looked up through the unique chat id index.
            Ok(sqlx::query_scalar::<_, String>(
                "SELECT held.value FROM json_each(?) held WHERE NOT EXISTS (SELECT 1 FROM chat \
                 WHERE chat.id=held.value AND chat.session_id=? AND chat.role='notice') \
                 ORDER BY held.key",
            )
            .bind(json!(ids).to_string())
            .bind(sid)
            .fetch_all(&self.pool)
            .await?)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_short_distinct_notice_ids_are_kept_up_to_the_bound() {
        let long = format!("notice:{}", "x".repeat(80));
        let list = format!("notice:a,user:b,,notice:a,{long},live:c,notice:d");
        assert_eq!(held_notice_ids(&list), ["notice:a", "notice:d"]);
        let many: Vec<String> = (0..60).map(|i| format!("notice:{i}")).collect();
        assert_eq!(held_notice_ids(&many.join(",")), many[..HELD_NOTICES_MAX]);
    }
}
