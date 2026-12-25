//! Shared-session work that needs root-compiled storage (account planes, run publication and
//! notifications). The directory, invites and help requests themselves are
//! `webagent_chat_host_storage::SharedChatStore`.
use super::*;
use webagent_chat_host_storage::SharedChatStore;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::shared_chat::SharedSessionStoreExt;
    #[tokio::test]
    async fn backfill_skips_an_unreadable_account_and_runs_once_per_account() {
        let root = tempfile::tempdir().unwrap();
        let store = Store::open(root.path()).await.unwrap();
        let id = |account: Value| account["user_id"].as_str().unwrap().to_owned();
        let good = id(store
            .create_user_account("good", "long-hash-placeholder")
            .await
            .unwrap());
        let bad = id(store
            .create_user_account("bad", "long-hash-placeholder")
            .await
            .unwrap());
        store
            .for_user(&good)
            .await
            .unwrap()
            .put(
                "session:older",
                &json!({"id":"older","agent_id":"shared_default"}),
            )
            .await
            .unwrap();
        // A folder where the database file belongs: this account cannot be opened.
        let blocked = root.path().join("user_data").join(&bad);
        std::fs::create_dir_all(blocked.join(format!("{bad}.db"))).unwrap();
        store.backfill_shared_directory().await.unwrap();
        assert!(store.shared_directory("older").await.unwrap().is_some());
        let marked = |user: &str| format!("shared_directory_backfilled:{user}");
        assert!(store.get(&marked(&good)).await.unwrap().is_some());
        assert!(store.get(&marked(&bad)).await.unwrap().is_none());
        // Once marked, an account is not read again.
        store
            .for_user(&good)
            .await
            .unwrap()
            .put(
                "session:newer",
                &json!({"id":"newer","agent_id":"shared_default"}),
            )
            .await
            .unwrap();
        store.backfill_shared_directory().await.unwrap();
        assert!(store.shared_directory("newer").await.unwrap().is_none());
    }
    #[tokio::test]
    async fn invitations_are_single_use_hashed_and_shared_directory_is_immutable() {
        let root = tempfile::tempdir().unwrap();
        let store = Store::open(root.path()).await.unwrap();
        store
            .register_shared_session("admin", "chat-one", "shared_default")
            .await
            .unwrap();
        assert!(store
            .register_shared_session("other", "chat-one", "shared_default")
            .await
            .is_err());
        let issued = store
            .shared_invite_issue("chat-one", "admin", "req-one", 86400)
            .await
            .unwrap();
        let token = issued["token"].as_str().unwrap().to_owned();
        let stored: String = sqlx::query_scalar("SELECT token_hash FROM shared_invitations")
            .fetch_one(&store.app_pool)
            .await
            .unwrap();
        assert_ne!(stored, token);
        let (a, b) = tokio::join!(
            store.shared_invite_redeem(&token, "first"),
            store.shared_invite_redeem(&token, "second")
        );
        assert_ne!(a.is_ok(), b.is_ok());
        assert_eq!(
            store.shared_participants("chat-one").await.unwrap().len(),
            2
        );
        assert_eq!(
            store.shared_sessions_for("unrelated").await.unwrap().len(),
            0
        );
    }
    #[tokio::test]
    async fn revoked_and_expired_invitations_fail() {
        let root = tempfile::tempdir().unwrap();
        let store = Store::open(root.path()).await.unwrap();
        store
            .register_shared_session("admin", "chat-one", "shared_default")
            .await
            .unwrap();
        let issued = store
            .shared_invite_issue("chat-one", "admin", "req-one", 86400)
            .await
            .unwrap();
        store
            .shared_invite_revoke("chat-one", issued["id"].as_str().unwrap())
            .await
            .unwrap();
        assert!(store
            .shared_invite_redeem(issued["token"].as_str().unwrap(), "first")
            .await
            .is_err());
        let issued = store
            .shared_invite_issue("chat-one", "admin", "req-two", 1)
            .await
            .unwrap();
        sqlx::query("UPDATE shared_invitations SET expires_at=0")
            .execute(&store.app_pool)
            .await
            .unwrap();
        assert!(store
            .shared_invite_redeem(issued["token"].as_str().unwrap(), "first")
            .await
            .is_err());
    }
}

/// Store methods of this file as a root-local extension trait (root split S1): the root's
/// `Store` can become a plain alias of the storage handle once no inherent impl remains.
pub(crate) trait SharedSessionStoreExt {
    async fn backfill_shared_directory(&self) -> Result<()>;
    async fn publish_shared_join(&self, sid: &str, user: &str, name: &str) -> Result<()>;
}
impl SharedSessionStoreExt for Store {
    /// Register each account's older sessions in the shared directory, once per account (new
    /// sessions register when they are created). An account that cannot be read is skipped
    /// and retried at the next start, so it never stops startup for everyone else.
    async fn backfill_shared_directory(&self) -> Result<()> {
        self.shared_schema().await?;
        for user in self.all_user_ids().await? {
            let marker = format!("shared_directory_backfilled:{user}");
            if self.get(&marker).await?.is_some() {
                continue;
            }
            let backfilled = async {
                let store = self.for_user(&user).await?;
                for session in store.list("session:").await? {
                    let Some(sid) = session["id"].as_str() else {
                        continue;
                    };
                    self.register_shared_session(
                        &user,
                        sid,
                        session["agent_id"].as_str().unwrap_or("shared_default"),
                    )
                    .await?;
                }
                anyhow::Ok(())
            }
            .await;
            match backfilled {
                Ok(()) => self.put(&marker, &json!({})).await?,
                Err(error) => {
                    tracing::warn!(%error, "Shared directory backfill skipped an unreadable account")
                }
            }
        }
        Ok(())
    }
    async fn publish_shared_join(&self, sid: &str, user: &str, name: &str) -> Result<()> {
        let rid = format!("join:{sid}:{user}");
        let id = format!("working:{rid}:notice");
        let mut tx = self.pool.begin().await?;
        let existing: Option<i64> = sqlx::query_scalar("SELECT seq FROM chat WHERE id=?")
            .bind(&id)
            .fetch_optional(&mut *tx)
            .await?;
        if existing.is_some() {
            tx.commit().await?;
            return Ok(());
        }
        self.insert_working_message(&mut tx, sid, &rid, &id, &format!("{name} joined this chat"))
            .await?;
        let meta = json!({"kind":"participant_joined","author_id":user,"author_name":name,"context_eligible":false,"queued":false});
        self.write_document(&mut tx, &format!("message_meta:{id}"), &meta)
            .await?;
        self.write_document(&mut tx, &format!("message_meta:{rid}"), &meta)
            .await?;
        // A stable publication receipt makes membership-first crash recovery replay safe.

        tx.commit().await?;
        Ok(())
    }
}

#[cfg(test)]
mod retry_tests {
    use super::*;
    #[tokio::test]
    async fn invitation_retry_preserves_token_and_expiration_without_storing_token() {
        let root = tempfile::tempdir().unwrap();
        let store = Store::open(root.path()).await.unwrap();
        store
            .register_shared_session("admin", "retry-chat", "shared_default")
            .await
            .unwrap();
        let one = store
            .shared_invite_issue("retry-chat", "admin", "stable", 3600)
            .await
            .unwrap();
        let two = store
            .shared_invite_issue("retry-chat", "admin", "stable", 3600)
            .await
            .unwrap();
        assert_eq!(one, two);
        assert!(store
            .shared_invite_issue("retry-chat", "admin", "stable", 7200)
            .await
            .is_err());
        let token = one["token"].as_str().unwrap();
        let redeemed = store.shared_invite_redeem(token, "alice").await.unwrap();
        assert!(redeemed.1);
        let retry = store.shared_invite_redeem(token, "alice").await.unwrap();
        assert!(!retry.1);
        assert_eq!(
            store
                .shared_invite_session_for(token, "alice")
                .await
                .unwrap()
                .as_deref(),
            Some("retry-chat")
        );
        assert!(store
            .shared_invite_session_for(token, "bob")
            .await
            .unwrap()
            .is_none());
        assert!(store.shared_invite_redeem(token, "bob").await.is_err());
    }
}

/// Store methods of this file as a root-local extension trait (root split S1): the root's
/// `Store` can become a plain alias of the storage handle once no inherent impl remains.
pub(crate) trait SharedSessionAccessStoreExt {
    async fn shared_help_finish(&self, sid: &str, status: &str, actor: &str) -> Result<Value>;
}
impl SharedSessionAccessStoreExt for Store {
    async fn shared_help_finish(&self, sid: &str, status: &str, actor: &str) -> Result<Value> {
        if !matches!(status, "resolved" | "cancelled") {
            bail!("Invalid help state");
        }
        let key = format!("shared_help:{sid}");
        let mut tx = self.pool.begin().await?;
        sqlx::query("UPDATE docs SET key=key WHERE key=?")
            .bind(format!("session:{sid}"))
            .execute(&mut *tx)
            .await?;
        let raw = sqlx::query_scalar::<_, Vec<u8>>("SELECT value FROM docs WHERE key=?")
            .bind(&key)
            .fetch_optional(&mut *tx)
            .await?;
        let mut value = raw
            .as_ref()
            .map(|raw| self.unseal(raw))
            .transpose()?
            .unwrap_or(json!({"status":"none"}));
        if value["status"] == "pending" {
            value["status"] = json!(status);
            value["resolved_by"] = json!(actor);
            value["resolved_at"] = json!(webagent_host_core::now());
            self.write_document(&mut tx, &key, &value).await?;
            sqlx::query("INSERT INTO events(session_id,kind,payload) VALUES(?,'help_changed',?)")
                .bind(sid)
                .bind(self.encode_user_record(&value)?)
                .execute(&mut *tx)
                .await?;
            let kind = if status == "resolved" {
                "session.help_resolved"
            } else {
                "session.help_cancelled"
            };
            let event_key = format!(
                "help:{}:{status}",
                value["id"]
                    .as_str()
                    .ok_or_else(|| anyhow!("Help identity missing"))?
            );
            self.stage_notification(&mut tx, &event_key, kind, sid, None, Some(status))
                .await?;
            sqlx::query("UPDATE notification_stage SET actor=? WHERE event_id=?")
                .bind(actor)
                .bind(format!("{}:{event_key}", self.user_id))
                .execute(&mut *tx)
                .await?;
            // A request the agent made ends like its other requests to a person.
            if let Some(run) = value["asked_by_run"].as_str() {
                use webagent_person_requests::requests;
                let notice = webagent_person_requests::Notice {
                    event: &format!("request:{event_key}"),
                    run_id: Some(run),
                    title: "Request: help from a person",
                    status,
                    reply: if status == "resolved" {
                        "A team member joined this chat. Let them lead; add something only where it helps."
                    } else {
                        "The request for a team member was cancelled. Do not ask again unless the person brings it up."
                    },
                };
                let row = requests::help_row(value["id"].as_str().unwrap_or_default());
                let to = if status == "resolved" {
                    requests::State::Completed
                } else {
                    requests::State::Dismissed
                };
                webagent_person_requests::end_request(&mut tx, self, sid, &row, to, notice).await?;
            }
        }
        tx.commit().await?;
        Ok(value)
    }
}
