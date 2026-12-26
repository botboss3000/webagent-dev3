//! Shared-session work that needs root-compiled storage (account planes, run publication and
//! notifications). The directory, invites and help requests themselves are
//! `webagent_chat_host_storage::SharedChatStore`.
use super::*;
use webagent_access::chat_people;
use webagent_chat_host_storage::SharedChatStore;
use webagent_store_host::participation::ParticipationStoreExt;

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
    /// Records on the chat (this store is its owner's) that `user` joined, left or was removed,
    /// with a line in the transcript, in one transaction. Someone who goes loses their messages
    /// still waiting in the queue. A repeat changes nothing and writes no line. True when a line
    /// was written.
    async fn publish_shared_change(
        &self,
        sid: &str,
        user: &str,
        name: &str,
        role: &str,
        owner_name: &str,
        change: PersonChange,
    ) -> Result<bool>;
    /// Takes a message still waiting in the chat's queue back for `actor`, its author or the
    /// chat's owner. Nothing runs or reads it afterwards.
    async fn withdraw_queued(&self, sid: &str, rid: &str, actor: &str) -> Result<Withdrawal>;
}

/// What became of a request to take a waiting message back.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Withdrawal {
    Done,
    /// It is not waiting (any more).
    NotWaiting,
    /// It is someone else's.
    NotTheirs,
}

/// What happened to a person in a chat.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PersonChange {
    Joined,
    Left,
    Removed,
}
impl PersonChange {
    /// The person's state in the chat's record, the kind of the transcript line and its text.
    fn describe(self, name: &str) -> (&'static str, &'static str, String) {
        match self {
            Self::Joined => (
                chat_people::JOINED,
                "participant_joined",
                format!("{name} joined this chat"),
            ),
            Self::Left => (
                chat_people::LEFT,
                "participant_left",
                format!("{name} left this chat"),
            ),
            Self::Removed => (
                chat_people::REMOVED,
                "participant_removed",
                format!("{name} was removed from this chat"),
            ),
        }
    }
}

/// The global marker of `backfill_shared_people`.
const PEOPLE_BACKFILLED: &str = "shared_people_backfilled";

/// The name `user` shows to others: the account id when none is set.
pub(crate) async fn shown_name(store: &Store, user: &str) -> Result<String> {
    let profile = store.user_profile(user).await?.unwrap_or_default();
    Ok(profile["display_name"].as_str().unwrap_or(user).to_owned())
}

/// Records everyone who joined a chat before the chat kept that record, without a transcript
/// line. Once per installation; an account that cannot be read is skipped and the marker left
/// out, so the next start tries again.
async fn backfill_shared_people(store: &Store) -> Result<()> {
    if store.get(PEOPLE_BACKFILLED).await?.is_some() {
        return Ok(());
    }
    let rows: Vec<(String, String, String)> = sqlx::query_as(
        "SELECT p.session_id,p.user_id,s.owner_id FROM shared_participants p JOIN shared_sessions s ON s.session_id=p.session_id WHERE p.user_id<>s.owner_id ORDER BY p.session_id,p.joined_at",
    )
    .fetch_all(&store.app_pool)
    .await?;
    let mut complete = true;
    for (sid, user, owner) in rows {
        let recorded = async {
            let name = shown_name(store, &user).await?;
            let owner_name = shown_name(store, &owner).await?;
            let owned = store.for_user(&owner).await?;
            let key = format!("session:{sid}");
            let mut tx = owned.pool.begin().await?;
            let Some(mut session) = locked_session(&owned, &mut tx, &key).await? else {
                return anyhow::Ok(());
            };
            if chat_people::set_person(
                &mut session,
                (owner.as_str(), owner_name.as_str()),
                &user,
                &name,
                chat_people::PARTICIPANT,
                chat_people::JOINED,
            ) {
                owned.write_document(&mut tx, &key, &session).await?;
            }
            tx.commit().await?;
            Ok(())
        }
        .await;
        if let Err(error) = recorded {
            complete = false;
            tracing::warn!(%error, "Shared people backfill skipped an unreadable chat");
        }
    }
    if complete {
        store.put(PEOPLE_BACKFILLED, &json!({})).await?;
    }
    Ok(())
}

/// The chat's record read under the transaction's write lock; `None` when there is none.
async fn locked_session(
    store: &Store,
    tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    key: &str,
) -> Result<Option<Value>> {
    sqlx::query("UPDATE docs SET key=key WHERE key=?")
        .bind(key)
        .execute(&mut **tx)
        .await?;
    sqlx::query_scalar::<_, Vec<u8>>("SELECT value FROM docs WHERE key=?")
        .bind(key)
        .fetch_optional(&mut **tx)
        .await?
        .map(|raw| store.unseal(&raw))
        .transpose()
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
        backfill_shared_people(self).await
    }
    async fn publish_shared_change(
        &self,
        sid: &str,
        user: &str,
        name: &str,
        role: &str,
        owner_name: &str,
        change: PersonChange,
    ) -> Result<bool> {
        let (state, kind, text) = change.describe(name);
        let owner = self.current_user_id();
        let key = format!("session:{sid}");
        let _context_guard = self.context_gate.write().await;
        let mut tx = self.pool.begin().await?;
        let mut session = locked_session(self, &mut tx, &key)
            .await?
            .ok_or_else(|| anyhow!("Session not found"))?;
        let member = &session["people"]["members"][user];
        let staff_in = session["operator_joined"][user] == true;
        // Staff who joined before this record existed have no entry; they still leave.
        let announced = if change == PersonChange::Joined {
            member["state"] != state
        } else {
            staff_in || member.is_null() || member["state"] == chat_people::JOINED
        };
        let mut changed = (announced || change == PersonChange::Joined)
            && chat_people::set_person(&mut session, (owner, owner_name), user, name, role, state);
        if change != PersonChange::Joined {
            if let Some(staff) = session
                .get_mut("operator_joined")
                .and_then(Value::as_object_mut)
            {
                changed |= staff.remove(user).is_some();
            }
            changed |= self
                .drop_queued(&mut tx, sid, &mut session, |item| {
                    item["message"]["author_id"] != user
                })
                .await?
                > 0;
        }
        if changed {
            self.write_document(&mut tx, &key, &session).await?;
        }
        if announced {
            // A fresh id each time: someone who comes back is announced again.
            let rid = format!("{kind}:{}", uuid::Uuid::new_v4());
            let id = format!("working:{rid}:notice");
            self.insert_working_message(&mut tx, sid, &rid, &id, &text)
                .await?;
            let meta = json!({"kind":kind,"author_id":user,"author_name":name,"context_eligible":false,"queued":false});
            self.write_document(&mut tx, &format!("message_meta:{id}"), &meta)
                .await?;
            self.write_document(&mut tx, &format!("message_meta:{rid}"), &meta)
                .await?;
        }
        tx.commit().await?;
        self.context_cache
            .lock()
            .unwrap()
            .invalidate(&self.context_cache_key(sid));
        Ok(announced)
    }
    async fn withdraw_queued(&self, sid: &str, rid: &str, actor: &str) -> Result<Withdrawal> {
        let key = format!("session:{sid}");
        let _context_guard = self.context_gate.write().await;
        let mut tx = self.pool.begin().await?;
        let Some(mut session) = locked_session(self, &mut tx, &key).await? else {
            return Ok(Withdrawal::NotWaiting);
        };
        let owner = self.current_user_id();
        let Some(author) = session["message_queue"]
            .as_array()
            .into_iter()
            .flatten()
            .find(|item| item["message"]["run_id"] == rid)
            .map(|item| item["message"]["author_id"].as_str().unwrap_or(owner))
        else {
            return Ok(Withdrawal::NotWaiting);
        };
        if actor != owner && actor != author {
            return Ok(Withdrawal::NotTheirs);
        }
        self.drop_queued(&mut tx, sid, &mut session, |item| {
            item["message"]["run_id"] != rid
        })
        .await?;
        self.write_document(&mut tx, &key, &session).await?;
        tx.commit().await?;
        self.context_cache
            .lock()
            .unwrap()
            .invalidate(&self.context_cache_key(sid));
        Ok(Withdrawal::Done)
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
