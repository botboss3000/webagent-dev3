//! Tests of `webagent_chat_host_storage::search` that open the whole app's `Store`.
use super::*;
use webagent_chat_host_storage::search::{snippet, Cursor, PAGE_BYTES, RECORD_BYTES};
use webagent_chat_host_storage::SessionSearch;

#[cfg(test)]
mod tests {
    use super::*;
    #[tokio::test]
    async fn private_search_bounds_continuation_and_encryption() {
        let root = tempfile::tempdir().unwrap();
        let store = Store::open(root.path()).await.unwrap();
        store.put("session:a",&json!({"id":"a","title":"Needle α","checkpoint_input":[{"content":"internal-only"}]})).await.unwrap();
        store
            .put("session:b", &json!({"id":"b","title":"other"}))
            .await
            .unwrap();
        let mut tx = store.pool.begin().await.unwrap();
        store
            .insert_chat(
                &mut tx,
                "a",
                "r",
                "assistant",
                &json!("你好 NEEDLE <script>alert(1)</script>"),
            )
            .await
            .unwrap();
        tx.commit().await.unwrap();
        let first = store
            .search_private_sessions("needle", "active", 1, None)
            .await
            .unwrap();
        assert_eq!(first["results"][0]["kind"], "title");
        let token = first["continuation"].as_str().unwrap();
        assert!(!token.contains("needle"));
        let next = store
            .search_private_sessions("NEEDLE", "active", 50, Some(token))
            .await
            .unwrap();
        assert_eq!(next["results"][0]["kind"], "message");
        assert!(next["results"][0]["snippet"]
            .as_str()
            .unwrap()
            .contains("<script>"));
        assert_eq!(next["scan_complete"], true);
        assert!(store
            .search_private_sessions("different", "active", 50, Some(token))
            .await
            .is_err());
        assert!(store
            .search_private_sessions("needle", "archived", 50, Some(token))
            .await
            .is_err());
        let mut tampered = token.to_owned();
        // Always change the encrypted token, including when its first byte is ff.
        let replacement = if &tampered[..2] == "ff" { "00" } else { "ff" };
        tampered.replace_range(0..2, replacement);
        assert!(store
            .search_private_sessions("needle", "active", 50, Some(&tampered))
            .await
            .is_err());
        sqlx::query("INSERT INTO user_accounts(user_id,username,value) VALUES('searchother','searchother',?)")
            .bind(store.seal_account(&json!({"user_id":"searchother","username":"searchother"})).unwrap()).execute(&store.accounts_pool).await.unwrap();
        let other = store.for_user("searchother").await.unwrap();
        assert!(other
            .search_private_sessions("needle", "active", 50, Some(token))
            .await
            .is_err());
        assert!(other
            .search_private_sessions("needle", "active", 50, None)
            .await
            .unwrap()["results"]
            .as_array()
            .unwrap()
            .is_empty());
        assert!(store
            .search_private_sessions("internal-only", "active", 50, None)
            .await
            .unwrap()["results"]
            .as_array()
            .unwrap()
            .is_empty());
        for i in 0..140 {
            store
                .put(
                    &format!("session:z{i:03}"),
                    &json!({"id":format!("z{i:03}"),"title":"missing"}),
                )
                .await
                .unwrap();
        }
        let page = store
            .search_private_sessions("absent", "active", 50, None)
            .await
            .unwrap();
        assert_eq!(page["scanned_records"], 128);
        assert!(page["continuation"].is_string());
        let end = store
            .search_private_sessions("absent", "active", 50, page["continuation"].as_str())
            .await
            .unwrap();
        assert_eq!(end["scan_complete"], true);
        let reopened = Store::open(root.path()).await.unwrap();
        assert_eq!(
            reopened
                .search_private_sessions("needle", "active", 50, Some(token))
                .await
                .unwrap()["results"]
                .as_array()
                .unwrap()
                .len(),
            1
        );
        let raw: Vec<u8> = sqlx::query_scalar("SELECT value FROM docs WHERE key='session:a'")
            .fetch_one(&store.pool)
            .await
            .unwrap();
        assert!(!String::from_utf8_lossy(&raw).contains("Needle"));
    }
    #[tokio::test]
    async fn private_search_byte_budget_preserves_unscanned_matches() {
        // Budgets count stored bytes; fix them by storing records uncompressed.
        webagent_storage::compression::Compression::force(Default::default());
        let root = tempfile::tempdir().unwrap();
        let store = Store::open(root.path()).await.unwrap();
        for i in 0..6 {
            store.put(&format!("session:s{i}"), &json!({"id":format!("s{i}"),"title":"needle","checkpoint_input":"x".repeat(RECORD_BYTES-2048)})).await.unwrap();
        }
        let first = store
            .search_private_sessions("needle", "active", 50, None)
            .await
            .unwrap();
        assert_eq!(first["results"].as_array().unwrap().len(), 4);
        assert!(first["scanned_bytes"].as_u64().unwrap() <= PAGE_BYTES as u64);
        // Later keys above the initial upper bound are excluded by this search.
        store
            .put("session:z", &json!({"id":"z","title":"needle"}))
            .await
            .unwrap();
        let next = store
            .search_private_sessions("needle", "active", 50, first["continuation"].as_str())
            .await
            .unwrap();
        assert_eq!(next["results"].as_array().unwrap().len(), 2);
        assert_eq!(next["results"][0]["session_id"], "s4");
        assert_eq!(next["scan_complete"], true);
        assert_eq!(next["skipped_oversized_total"], 0);
    }
    #[tokio::test]
    async fn private_search_archive_size_expiry_and_validation() {
        webagent_storage::compression::Compression::force(Default::default());
        let root = tempfile::tempdir().unwrap();
        let store = Store::open(root.path()).await.unwrap();
        store
            .put(
                "session:a",
                &json!({"id":"a","title":"needle","status":"archived"}),
            )
            .await
            .unwrap();
        store
            .put(
                "session:b",
                &json!({"id":"b","title":"needle","checkpoint_input":"x".repeat(RECORD_BYTES)}),
            )
            .await
            .unwrap();
        let result = store
            .search_private_sessions("needle", "active", 50, None)
            .await
            .unwrap();
        assert_eq!(result["skipped_oversized_total"], 1);
        assert_eq!(result["incomplete_due_to_size"], true);
        assert!(result["results"].as_array().unwrap().is_empty());
        assert_eq!(
            store
                .search_private_sessions("needle", "archived", 50, None)
                .await
                .unwrap()["results"][0]["session_id"],
            "a"
        );
        for (q, s, l) in [
            ("", "active", 1),
            ("needle", "all", 1),
            ("needle", "active", 0),
            ("needle", "active", 51),
            ("bad\nquery", "active", 1),
        ] {
            assert!(store.search_private_sessions(q, s, l, None).await.is_err());
        }
        let page = store
            .search_private_sessions("needle", "archived", 1, None)
            .await
            .unwrap();
        let token = page["continuation"].as_str().unwrap();
        let bytes: Vec<u8> = (0..token.len())
            .step_by(2)
            .map(|i| u8::from_str_radix(&token[i..i + 2], 16).unwrap())
            .collect();
        let mut c: Cursor = serde_json::from_value(store.unseal(&bytes).unwrap()).unwrap();
        c.expires = 0;
        let expired = store
            .seal(&serde_json::to_value(c).unwrap())
            .unwrap()
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect::<String>();
        assert!(store
            .search_private_sessions("needle", "archived", 1, Some(&expired))
            .await
            .is_err());
        assert!(snippet("İstanbul 你好", "i\u{307}stanbul").is_some());
    }
}
